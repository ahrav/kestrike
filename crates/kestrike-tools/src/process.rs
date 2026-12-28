//! Signals and child processes that the tools share: the record of the handled signals and its
//! handlers, the hold and the block of those signals, the refusal of a run with SIGCHLD ignored, the
//! reading of a child's exit, the wait for a child that sees a recorded signal, the captured child, and
//! the stop of a process group that a child leads.
//!
//! The handlers of SIGINT, SIGTERM and SIGHUP record the first of them in [`INTERRUPT`] and count each
//! delivery; a later signal leaves the first one as it is.
//! The tools `bounded-start`, `weaken-orderings`, `plant-runner`, `mutants-diff`, `model-links`,
//! `chaos-receipt-replay`, `suite-with-selection` and `quint-check` install these handlers, and
//! `red-green` installs handlers of its own that record into the same value. Each of these tools
//! reads the record between its own steps through [`Interrupt::check`] or [`Interrupt::recorded`].
//! The tools `tla-check`, `reproduce-test`, `lane-supervise` and `chaos-run-scenario` also install these handlers and read the record between their own steps through [`Interrupt::check`] or [`Interrupt::recorded`].
//! While a child runs, `tla_check::run::Java::observe` checks the record after each successful child poll.
//! `lane-supervise` passes a record-reading predicate to its own poll while waiting for the command's launch and exit. Its post-exit drain passes the same predicate for the grace period between TERM and KILL.
//! While `chaos-run-scenario` waits for a campaign command, `Stopper::followed` reads [`Interrupt::deliveries`] before each pause.
//! The fixture writers `standbys_fixtures`, `tenure_fixtures` and `loss_fixtures` install these
//! handlers where their jobs run under a limit. While such a job starts and runs,
//! `fixtures::quint` passes its read of the record to [`polled`].
//! While a child runs, the following waits check the record: [`capture`] in `weaken-orderings`;
//! [`captured`] in `weaken-orderings`, `plant-runner`, `mutants-diff` and `red-green`;
//! [`exited_within`] in `plant-runner`; [`captured_within`] in `chaos-receipt-replay`;
//! [`kept_within`] in `probe-fence`;
//! [`captured_from`] in the startup probes of `quint-check`; the check that `mutants-diff` passes to
//! [`leader_left_within`] and that the library modules `test_run`, `bounded_start` and `quint_check`
//! pass to [`leader_left_by`]; and a poll of its own in `weaken-orderings`, `suite-with-selection`
//! and `red-green`. Only interrupt-aware waits check the record; [`exited_by`]
//! passes a predicate that always returns `false`. A signal recorded during startup remains available
//! when a wait checks for interruption. A wait can return a completed result before that check. An
//! interrupt-aware wait polls the child and checks the record between pauses that start at 0.5 ms and
//! double up to a cap, 20 ms unless the caller names another, on the monotonic clock.
//!
//! The group stop first opens the leader's process descriptor (`Identity`) and uses the descriptor
//! to check the leader's state after each read of `/proc/<pid>/stat`, before each group signal and
//! before each wait. The stop also uses the descriptor to send the leader SIGKILL. The descriptor
//! names the process that stood at the child's id at the open. That process is the caller's child
//! while the caller is the leader's only waiter from its start until the stop returns: the caller
//! reserves waits that can reap the leader, including wait-any calls, for itself. SIGCHLD uses the
//! default disposition or a handler, with `SA_NOCLDWAIT` clear in either case. The stop reaps the
//! leader only after its last signal, so under that contract the leader's id names its group while
//! the stop signals it. A signal to the group and the reap through the caller's handle go by the
//! id, each directly behind an answer through the descriptor that the leader is an unreaped child
//! of this process; a leader that the descriptor identifies as reaped ends the stop before any
//! further PID-based signal or wait. [`GroupStopped::ReapedElsewhere`] reports a reap outside the
//! stop. Outside its cleanup, a question through the descriptor that fails ends the stop with its
//! error at once, and so does an answer of running or ended behind a record that names another
//! parent or behind `ESRCH` from the leader's own SIGKILL. Inside the cleanup a failed question
//! ends the cleanup, and the stop returns the error that led to the cleanup. Where `pidfd_open`
//! fails with `EMFILE`, `ENFILE` or `ENOMEM`, the stop runs [`stop_by_id`]. It returns `InvalidInput`
//! if [`admitted`] rejects a bound; otherwise it reports the
//! open's error. [`leader`], [`leader_left_within`] and [`leader_left_by`] run
//! outside a stop: they read the state file by the id and, where it is missing, as in a procfs that
//! hides the processes of another user, ask the kernel by the id through [`held`].
//!
//! A start that registers [`exec_last`]'s hook last reports the kernel's refusal of a file as its
//! error: that hook calls `execve` on each candidate path of the program. The standard library's own
//! start after a hook calls `execvp`, which in glibc runs a file the kernel refuses with `ENOEXEC`
//! by `/bin/sh`; each of the crate's starts that registers a hook of its own calls [`exec_last`]
//! directly ahead of the start.
//!
//! A start without a hook that hands in the child's environment and names its program by a bare
//! name goes through [`spawned`]: the starts of `git::spawned`, the measurement frame's runner, the
//! Quint program of `fixtures::quint`, the startup probes of `quint_check`, the `java` of `tla_check`,
//! the programs of the GenMC, Quint, TLC, RC11 and Verus identity checks and the `cargo` of `plants::roots`.
//! `spawned` searches [`candidates`] in order under the caller's [`Overlong`] rule. The per-candidate search attempts one standard-library spawn per path reached. The hook path attempts one spawn; the child calls `execve` for each path it reaches under the same rule.
//! The [`exec_last`] hook uses [`Overlong::Refused`]. With that rule, the hook and `spawned` try the same candidate path spellings on
//! every C library, and where the library starts a command named by a path through `posix_spawn`
//! the search makes no `fork`. The search and the hook were run on glibc alone; no lane builds a
//! musl target, so every sentence about musl is by the code and the C library's source, by no
//! run.
//!
//! The pooled start of `fixtures::quint` supplies the child's environment and registers a
//! `pre_exec` hook, so it uses [`spawned_hooked`]. The forked child of [`spawned_hooked`] runs
//! the hook of [`exec_last`], which tries the candidates from [`candidates`] in order under the
//! caller's rule for an overlong entry.
//!
//! The starts of the following programs go through the standard library's own start with the
//! inherited environment, so the standard library searches this process's `PATH` for a bare program
//! name: the first word of the FIS controller's AWS command, the program `--qemu` names for the
//! guest binder, the `git` and `bash` of `plants_due`, the `uname` and `cargo` of
//! `suite-with-selection` and the `git` of the receipt verifier.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::ffi::{CString, OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::environ::Environ;

pub const SIGNALS: [i32; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];
/// The wait for a captured child after SIGKILL.
pub(crate) const GRACE: Duration = Duration::from_secs(10);
/// The longest pause between two checks of a child and of the record while a tool waits; the pause
/// starts at [`FIRST_PAUSE`] and doubles up to this bound.
pub(crate) const POLL: Duration = Duration::from_millis(20);
/// The first pause between two checks of a child while a tool waits.
pub(crate) const FIRST_PAUSE: Duration = Duration::from_micros(500);

/// The record of the handled signals: the first one, 0 while none has arrived, the count of deliveries,
/// and the depth of the holds that stand.
#[derive(Debug, Default)]
pub struct Interrupt {
    first: AtomicI32,
    deliveries: AtomicUsize,
    holds: AtomicUsize,
}

/// The handlers [`install_handlers`] installs record into this value.
pub static INTERRUPT: Interrupt = Interrupt::new();

/// A recorded signal that ended a step: the signal's number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interrupted(pub i32);

impl Interrupt {
    pub const fn new() -> Self {
        Self {
            first: AtomicI32::new(0),
            deliveries: AtomicUsize::new(0),
            holds: AtomicUsize::new(0),
        }
    }

    /// `record` keeps the first signal, the one [`Interrupt::recorded`] and [`Interrupt::check`] report,
    /// and counts each delivery up to `usize::MAX`. A signal handler may call `record` because it uses
    /// only atomic integer operations.
    pub fn record(&self, signal: i32) {
        let _ = self
            .first
            .compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst);
        let _ = self
            .deliveries
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                count.checked_add(1)
            });
    }

    /// The first recorded signal.
    pub fn recorded(&self) -> Option<i32> {
        Some(self.first.load(Ordering::SeqCst)).filter(|&signal| signal != 0)
    }

    /// The count of the signals recorded so far, the first included.
    pub fn deliveries(&self) -> usize {
        self.deliveries.load(Ordering::SeqCst)
    }

    /// `hold` starts a hold of the recorded signals, which lasts until [`Hold::release`] or its drop. Holds
    /// nest: the release that ends the last hold standing reports the first signal recorded by then, in
    /// whatever order the holds end, and every other release reports nothing. Within a hold the holder's
    /// own steps decide where a recorded signal takes effect.
    pub fn hold(&self) -> Hold<'_> {
        self.holds.fetch_add(1, Ordering::SeqCst);
        Hold { interrupt: self }
    }

    /// Whether a hold stands.
    pub fn held(&self) -> bool {
        self.holds.load(Ordering::SeqCst) > 0
    }

    /// `check` is the interruption of a recorded signal.
    ///
    /// # Errors
    ///
    /// A signal is recorded.
    pub fn check(&self) -> Result<(), Interrupted> {
        self.recorded()
            .map_or(Ok(()), |signal| Err(Interrupted(signal)))
    }
}

/// A hold of an [`Interrupt`]'s signals; [`Interrupt::hold`] starts one.
#[derive(Debug)]
#[must_use = "a hold lasts until its release or its drop"]
pub struct Hold<'a> {
    interrupt: &'a Interrupt,
}

impl Hold<'_> {
    /// `release` ends the hold.
    ///
    /// # Errors
    ///
    /// The release ends the last hold that stands while a signal is recorded: the interruption of the
    /// first one.
    pub fn release(self) -> Result<(), Interrupted> {
        let interrupt = self.interrupt;
        std::mem::forget(self);
        if interrupt.holds.fetch_sub(1, Ordering::SeqCst) == 1 {
            return interrupt.check();
        }
        Ok(())
    }
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.interrupt.holds.fetch_sub(1, Ordering::SeqCst);
    }
}

/// `blocked` runs `body` with each of [`SIGNALS`] blocked in the calling thread, and then sets the thread's
/// signal mask back to the one it held before. A signal delivered to the thread meanwhile stays pending
/// until the mask is set back, and its handler then runs.
///
/// # Errors
///
/// The mask cannot be changed, before `body` runs, or set back after it, when `body`'s value is dropped.
pub fn blocked<T>(body: impl FnOnce() -> T) -> io::Result<T> {
    let handled = handled_set();
    // SAFETY: all-zero bytes are a valid `sigset_t`, which `pthread_sigmask` overwrites with the mask it
    // held.
    let mut previous: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: `handled` is an initialized set and `previous` a set the call writes; both outlive it.
    let status = unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &handled, &mut previous) };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status));
    }
    /// Sets the mask back when `body` unwinds; the normal path sets it back itself and reports a failure.
    struct Restore(Option<libc::sigset_t>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(previous) = self.0.take() {
                let _ = mask(libc::SIG_SETMASK, &previous);
            }
        }
    }
    let mut restore = Restore(Some(previous));
    let value = body();
    restore.0 = None;
    mask(libc::SIG_SETMASK, &previous)?;
    Ok(value)
}

/// `ignored` holds when the signal's disposition is to ignore it.
fn ignored(signal: i32) -> io::Result<bool> {
    let (handler, _flags) = action(signal)?;
    Ok(handler == libc::SIG_IGN)
}

/// `action` returns the current disposition of `signal` as `(handler, flags)`.
fn action(signal: i32) -> io::Result<(libc::sighandler_t, libc::c_int)> {
    let mut current = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: a null new action makes `sigaction` only write the current disposition into
    // `current`, writable storage for one `sigaction` that outlives the call.
    let status = unsafe { libc::sigaction(signal, std::ptr::null(), current.as_mut_ptr()) };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    let read = current.as_ptr();
    // SAFETY: `read` points at the storage the call filled, and the handler and the flags are
    // integers the call wrote.
    Ok(unsafe {
        (
            std::ptr::addr_of!((*read).sa_sigaction).read(),
            std::ptr::addr_of!((*read).sa_flags).read(),
        )
    })
}

/// `handled_set` is the signal set that holds each of [`SIGNALS`].
pub(crate) fn handled_set() -> libc::sigset_t {
    // SAFETY: `sigemptyset` initializes the set that `set` points to, and `sigaddset` adds a valid signal
    // number to that initialized set; neither can fail on these arguments.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for signal in SIGNALS {
            libc::sigaddset(&mut set, signal);
        }
        set
    }
}

/// `install_handlers` makes each of [`SIGNALS`] that is not ignored record into [`INTERRUPT`], then
/// unblocks the three in the calling thread, so a run started with one of them blocked still receives it
/// and the threads and children started from that thread start with none of the three blocked. A signal
/// ignored at the start stays ignored, so a run under `nohup` outlives its terminal.
///
/// The three signals are blocked in the calling thread while the handlers register, because a handler
/// is installed in the kernel before its recording action is published: a signal sent in that window
/// stays pending and is recorded at the unblock. This holds only while the calling thread is the one
/// thread of the process able to receive the three, so a tool calls `install_handlers` before it starts
/// another thread. After blocking [`SIGNALS`], the calling thread attempts to unblock them whether
/// registration succeeds or fails.
///
/// # Errors
///
/// Reading a disposition, installing a handler or changing the signal mask fails.
pub fn install_handlers() -> io::Result<()> {
    let handled = handled_set();
    mask(libc::SIG_BLOCK, &handled)?;
    let installed = SIGNALS.into_iter().try_for_each(|signal| {
        if ignored(signal)? {
            return Ok(());
        }
        // SAFETY: the action only calls `Interrupt::record`, a compare-exchange and a bounded-increment
        // update of two atomics of a static, which take no lock and allocate nothing, so the action is
        // async-signal-safe.
        unsafe { signal_hook::low_level::register(signal, move || INTERRUPT.record(signal)) }
            .map(drop)
    });
    let unblocked = mask(libc::SIG_UNBLOCK, &handled);
    installed.and(unblocked)
}

pub(crate) fn mask(how: libc::c_int, set: &libc::sigset_t) -> io::Result<()> {
    // SAFETY: `set` is an initialized signal set that outlives the call, and a null old set makes
    // `pthread_sigmask` write nothing back.
    let status = unsafe { libc::pthread_sigmask(how, set, std::ptr::null_mut()) };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status));
    }
    Ok(())
}

/// `child_defaults` resets caught signals in [`SIGNALS`] to `SIG_DFL` and unblocks the signals in
/// `handled`; it calls only async-signal-safe functions, so a `pre_exec` hook may call it.
///
/// # Errors
///
/// A `sigaction` or `sigprocmask` call fails.
pub(crate) fn child_defaults(handled: &libc::sigset_t) -> io::Result<()> {
    for signal in SIGNALS {
        // SAFETY: zero is a valid value of `current`; the query writes the disposition into it, and
        // the update reads it with `sa_sigaction` set to `SIG_DFL`. `sigaction` is async-signal-safe.
        unsafe {
            let mut current: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(signal, std::ptr::null(), &mut current) != 0 {
                return Err(io::Error::last_os_error());
            }
            if current.sa_sigaction != libc::SIG_IGN && current.sa_sigaction != libc::SIG_DFL {
                current.sa_sigaction = libc::SIG_DFL;
                if libc::sigaction(signal, &current, std::ptr::null_mut()) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
        }
    }
    // SAFETY: `handled` is an initialized signal set, and a null old set makes `sigprocmask` write
    // nothing back; the call is async-signal-safe.
    if unsafe { libc::sigprocmask(libc::SIG_UNBLOCK, handled, std::ptr::null_mut()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `ignore_signals` sets each of [`SIGNALS`] to be ignored, so the children started after it inherit that
/// disposition.
///
/// # Errors
///
/// Setting a disposition fails.
pub fn ignore_signals() -> io::Result<()> {
    for signal in SIGNALS {
        // SAFETY: all-zero bytes are a valid `sigaction`; with `SIG_IGN` as its handler and an empty mask
        // it is a disposition that ignores the signal, and the old action is not read.
        let status = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = libc::SIG_IGN;
            libc::sigaction(signal, &action, std::ptr::null_mut())
        };
        if status != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// `ignore_file_size_signal` sets SIGXFSZ to be ignored in this process, so a write past the soft
/// file size limit returns `EFBIG` to its caller and ends no process.
///
/// # Errors
///
/// The disposition cannot be set.
pub(crate) fn ignore_file_size_signal() -> io::Result<()> {
    // SAFETY: `signal` takes a signal number and a disposition constant and touches no memory of the
    // caller.
    if unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) } == libc::SIG_ERR {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `file_size_signal_default` sets SIGXFSZ back to its default action; it calls only
/// async-signal-safe functions, so a `pre_exec` hook may call it before a child runs its program.
///
/// # Errors
///
/// The disposition cannot be set.
pub(crate) fn file_size_signal_default() -> io::Result<()> {
    // SAFETY: `signal` takes a signal number and a disposition constant, touches no memory of the
    // caller, and is async-signal-safe.
    if unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) } == libc::SIG_ERR {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `session` makes the child lead its own session, sets each of SIGINT, SIGTERM and SIGHUP that has a
/// handler to its default action, keeps an ignored one ignored, unblocks the three, and sets SIGXFSZ to
/// its default action.
pub(crate) fn session(command: &mut Command) {
    let handled = handled_set();
    // SAFETY: the hook runs in the forked child before `exec` and calls `setsid`, `child_defaults` and
    // `file_size_signal_default`, which their contracts state are async-signal-safe; the error path
    // reads `errno` alone. The closure owns its initialized `handled` set.
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            child_defaults(&handled)?;
            file_size_signal_default()
        });
    }
}

/// Whether a command's environment was cleared with `env_clear`, which the standard library's
/// stable accessors leave unreported; [`exec_last`] takes it from its caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Environment {
    /// The child starts from this process's environment with the command's own changes.
    Inherited,
    /// The child's environment contains exactly the variables the command set.
    Cleared,
}

/// What a child of [`exec_last`] passes to `execve`: the candidate paths in the order of the search,
/// the argument array, and the environment array, `None` where the child keeps the environment
/// block it inherits. Each array ends with a null pointer, and each of its other pointers leads
/// into the buffer of a `CString` that `_texts` owns.
struct Image {
    candidates: Vec<CString>,
    argv: Vec<*const libc::c_char>,
    envp: Option<Vec<*const libc::c_char>>,
    _texts: Vec<CString>,
}

// SAFETY: Each non-null pointer in `argv` and `envp` points into the heap buffer of a `CString`
// that `_texts` owns. A buffer keeps its address when the value moves and is freed only with the
// value, and `Image::of` is the last code to write a buffer or an array, so a thread may hold
// the value.
unsafe impl Send for Image {}
// SAFETY: `Image::of` leaves the arrays and their backing buffers immutable, so multiple threads
// can read them concurrently.
unsafe impl Sync for Image {}

/// The standard library reports this error message for a NUL byte in command data.
const NUL: &str = "nul byte found in provided data";

fn c_text(bytes: &[u8]) -> io::Result<CString> {
    CString::new(bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, NUL))
}

/// `default_path` is the search path the C library gives a program whose environment holds no
/// `PATH`. Under musl it is `/usr/local/bin:/bin:/usr/bin`, the list musl's `execvp` searches,
/// as a literal. On every other C library it is the value `confstr` returns for `_CS_PATH`, which
/// glibc's `execvp` searches.
///
/// # Errors
///
/// `default_path` returns an error if the second `confstr` call returns zero or a length greater
/// than the first call reported.
fn default_path() -> io::Result<Vec<u8>> {
    if cfg!(target_env = "musl") {
        return Ok(b"/usr/local/bin:/bin:/usr/bin".to_vec());
    }
    // SAFETY: with a null buffer of length 0, `confstr` writes nothing and returns the length the
    // value needs with its NUL.
    let needed = unsafe { libc::confstr(libc::_CS_PATH, std::ptr::null_mut(), 0) };
    let mut bytes = vec![0_u8; needed];
    // SAFETY: `bytes` is writable for `needed` bytes, the length passed, and outlives the call.
    let written = unsafe { libc::confstr(libc::_CS_PATH, bytes.as_mut_ptr().cast(), needed) };
    if written == 0 || written > needed {
        return Err(io::Error::other("confstr gives no default search path"));
    }
    bytes.truncate(written - 1);
    Ok(bytes)
}

/// The refusal of [`candidates`] for a search path that holds an overlong entry ahead of its last.
const OVERLONG: &str =
    "the child's PATH holds an entry of PATH_MAX bytes or more ahead of its last";

/// `Overlong` governs how [`candidates`] handles entries of `PATH_MAX` bytes or more in the
/// child's `PATH`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Overlong {
    /// [`candidates`] returns [`OVERLONG`] for a nonfinal overlong entry, even if an earlier
    /// entry contains the program. If the final entry is overlong, [`candidates`] returns only
    /// the candidates collected before it.
    Refused,
    /// [`candidates`] omits every overlong entry and keeps the order of the others. It returns
    /// `ENAMETOOLONG` for a search path whose entries are all overlong.
    Skipped,
}

/// `candidates` lists the paths a search for `program` tries, in order: `program` itself where it
/// is empty or holds a `/`; otherwise each entry of `path`, or of [`default_path`] where the child
/// has no `PATH`, joined with `program` by [`crate::paths::join`]: a `/` stands between them, the
/// entry's own where it ends in one. For a nonempty `program` without a `/`, these are the paths
/// glibc 2.34's `execvp` tries along that search path, except in three places. Behind an entry shorter than `PATH_MAX`
/// bytes that ends in a `/`, glibc adds a second `/`. Python's `subprocess` reuses the trailing
/// `/` for a bare program name. The candidate is then one byte shorter against the kernel's bound
/// on a path's length, and it is the filename `execve` receives, which the interpreter of a `#!`
/// script gets as the script's path. An empty entry gives `./` and `program`, where glibc and
/// Python try `program` alone: the kernel reads both against the child's working directory, as
/// it reads every relative candidate, and they name one file. Every candidate of a searched
/// program so holds a `/`, and a start that names its file by the candidate searches nothing
/// more. Under [`Overlong::Refused`], `candidates` refuses nonfinal entries of at least `PATH_MAX` bytes.
/// For such an entry, glibc 2.34 tries `program` alone in the working directory. An overlong final entry ends the list,
/// as in glibc. The list includes paths regardless of whether they exist.
///
/// [`Overlong::Refused`] rejects a nonfinal `PATH` entry of `PATH_MAX` bytes or more. A final
/// entry of that size ends the search. [`Overlong::Skipped`] omits each entry of that size and
/// keeps the order of the others. An entry of `PATH_MAX - 1` bytes gives its candidate under
/// both rules.
///
/// # Errors
///
/// `candidates` returns `ENAMETOOLONG` ahead of the start for a searched `program` of more than
/// `NAME_MAX` bytes, so a joined candidate is at most `entry.len() + 1 + NAME_MAX` bytes long
/// behind a nonempty entry and `2 + NAME_MAX` bytes behind an empty one.
/// Glibc tries each entry for such a name and returns the kernel's error, which is `ENOENT`
/// where every entry's directory is missing. `candidates` returns `InvalidInput` with
/// [`OVERLONG`] for a searched `program` where an entry of `PATH_MAX` bytes or more stands ahead
/// of the last, also where an entry ahead of it holds the program; Python passes such an entry
/// over with its error kept and tries the next one. A
/// caller builds the list ahead of its start, so the refusal comes back with no child started.
/// `candidates` returns `InvalidInput` if a generated candidate contains a NUL byte and
/// propagates errors from [`default_path`]. The [`OVERLONG`] error applies under
/// [`Overlong::Refused`].
/// Under [`Overlong::Skipped`], `candidates` returns `ENAMETOOLONG` for a searched `program` if every search path entry is at least `PATH_MAX` bytes long.
pub(crate) fn candidates(
    program: &OsStr,
    path: Option<&OsStr>,
    overlong: Overlong,
) -> io::Result<Vec<CString>> {
    let name = program.as_bytes();
    if name.is_empty() || name.contains(&b'/') {
        return Ok(vec![c_text(name)?]);
    }
    if name.len() > libc::NAME_MAX as usize {
        return Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
    }
    let path = match path {
        Some(path) => path.as_bytes().to_vec(),
        None => default_path()?,
    };
    let mut entries = path.split(|&byte| byte == b':').peekable();
    let mut found = Vec::new();
    while let Some(entry) = entries.next() {
        if entry.len() >= libc::PATH_MAX as usize {
            match overlong {
                Overlong::Skipped => continue,
                Overlong::Refused if entries.peek().is_none() => break,
                Overlong::Refused => {
                    return Err(io::Error::new(io::ErrorKind::InvalidInput, OVERLONG));
                }
            }
        }
        let entry = if entry.is_empty() { &b"./"[..] } else { entry };
        found.push(c_text(&crate::paths::join(entry, name))?);
    }
    if found.is_empty() && overlong == Overlong::Skipped {
        return Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
    }
    Ok(found)
}

/// `shown` reads from the standard library's alternate `Debug` text of `command` the two facts
/// its accessors leave out: whether the command's `arg0` differs from its program, and whether
/// its environment was cleared. The `Debug` format is an implementation detail of the toolchain
/// and can vary by toolchain; [`read`] expects the Rust 1.99.0 format.
///
/// # Errors
///
/// `shown` returns `InvalidInput`, in fixed words, for a text [`read`] refuses.
fn shown(command: &Command) -> io::Result<(bool, bool)> {
    read(&format!("{command:#?}")).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the command's debug form is unknown to this build, so its arg0 and the clearing of \
             its environment cannot be read",
        )
    })
}

/// The openings of the top-level lines the Rust 1.99.0 format prints behind the `env` field.
const BEHIND_ENV: [&str; 9] = [
    "    cwd: ",
    "    uid: ",
    "    gid: ",
    "    groups: ",
    "    stdin: ",
    "    stdout: ",
    "    stderr: ",
    "    pgroup: ",
    "    create_pidfd: ",
];

/// `read` takes three fields from the alternate `Debug` text of a command, each at its own line
/// and indentation: `program` on the second line, `args[0]` on the fourth after the `args`
/// opener on the third, and `clear` on the line after the `env` opener. The `env` opener is the
/// top-level line behind the closing line of `args`; where that line opens one of the
/// [`BEHIND_ENV`] fields or closes the text, the command's environment is unchanged and reads
/// as kept. The format prints `program` at field indentation and each escaped argument on one
/// eight-space-indented line, so `read` treats those argument lines as data. `read` returns
/// whether `arg0` differs from the program and whether the environment was cleared. `read`
/// returns `None` when a required line is missing or fails its prefix or literal check. It
/// ignores the first line and any lines after it determines `cleared`.
fn read(text: &str) -> Option<(bool, bool)> {
    let mut lines = text.lines().skip(1);
    let program = lines.next()?.strip_prefix("    program: ")?;
    if lines.next()? != "    args: [" {
        return None;
    }
    let first = lines.next()?.strip_prefix("        ")?;
    let mut lines = lines.skip_while(|line| line.starts_with("        "));
    if lines.next()? != "    ]," {
        return None;
    }
    let cleared = match lines.next()? {
        "    env: CommandEnv {" => match lines.next()? {
            "        clear: true," => true,
            "        clear: false," => false,
            _ => return None,
        },
        "}" => false,
        line if BEHIND_ENV.iter().any(|field| line.starts_with(field)) => false,
        _ => return None,
    };
    Some((program != first, cleared))
}

/// `agreed` holds `command` to what [`exec_last`] builds an image from: its `arg0` is its program,
/// and its environment is cleared exactly where `environment` is [`Environment::Cleared`].
///
/// # Errors
///
/// `agreed` propagates the error of [`shown`] and returns `InvalidInput` with fixed words for a
/// command that differs in either.
fn agreed(command: &Command, environment: Environment) -> io::Result<()> {
    let (renamed, cleared) = shown(command)?;
    let fault = if renamed {
        "the command sets an arg0 of its own, which the hook's image leaves out"
    } else if cleared != (environment == Environment::Cleared) {
        "the command's clearing of its environment differs from the one its start names"
    } else {
        return Ok(());
    };
    Err(io::Error::new(io::ErrorKind::InvalidInput, fault))
}

impl Image {
    /// `of` reads the program, the arguments and the environment changes back from `command`, so
    /// the image and the command come from one description. The environment is the one the
    /// standard library would install: with no change and no clearing, the inherited block;
    /// otherwise this process's variables, unless cleared, with the command's sets and removals
    /// applied, one entry a name in the order of the names' bytes. The search path is the value
    /// of the first entry of that environment that starts with `PATH=`, the entry `getenv` reads.
    ///
    /// # Errors
    ///
    /// `of` propagates errors from [`candidates`] and returns `InvalidInput` for a NUL byte in a
    /// variable's name or value. The standard library replaces a program or an argument that
    /// holds a NUL byte before an accessor returns it, and refuses the command at its start.
    fn of(command: &Command, environment: Environment, overlong: Overlong) -> io::Result<Self> {
        let cleared = environment == Environment::Cleared;
        let mut texts = vec![c_text(command.get_program().as_bytes())?];
        for argument in command.get_args() {
            texts.push(c_text(argument.as_bytes())?);
        }
        let arguments = texts.len();
        let changed = cleared || command.get_envs().next().is_some();
        let path = if changed {
            let mut variables = BTreeMap::new();
            if !cleared {
                variables.extend(std::env::vars_os());
            }
            for (name, value) in command.get_envs() {
                match value {
                    Some(value) => variables.insert(name.to_owned(), value.to_owned()),
                    None => variables.remove(name),
                };
            }
            for (name, value) in &variables {
                texts.push(c_text(&[name.as_bytes(), b"=", value.as_bytes()].concat())?);
            }
            texts[arguments..]
                .iter()
                .find_map(|entry| entry.as_bytes().strip_prefix(b"PATH="))
                .map(|value| OsStr::from_bytes(value).to_owned())
        } else {
            std::env::var_os("PATH")
        };
        let array = |texts: &[CString]| -> Vec<*const libc::c_char> {
            texts
                .iter()
                .map(|text| text.as_ptr())
                .chain([std::ptr::null()])
                .collect()
        };
        Ok(Self {
            candidates: candidates(command.get_program(), path.as_deref(), overlong)?,
            argv: array(&texts[..arguments]),
            envp: changed.then(|| array(&texts[arguments..])),
            _texts: texts,
        })
    }

    /// `exec` tries the candidates in order by `execve` and returns the error [`tried`] ends the
    /// search on. A call of `execve` that succeeds replaces the process, so `exec` returns after
    /// failed calls alone.
    fn exec(&self) -> io::Error {
        let envp = match &self.envp {
            Some(envp) => envp.as_ptr(),
            None => inherited(),
        };
        let failed = tried(&self.candidates, |candidate| -> io::Result<Infallible> {
            // SAFETY: `execve` is async-signal-safe. `candidate` is a NUL-terminated text, and
            // `argv` and `envp` are null-terminated arrays of pointers to NUL-terminated texts:
            // the image built them before the fork and this child only reads them, or `envp` is
            // the block the child inherited. A call that returns has failed and left the child
            // as it was.
            unsafe { libc::execve(candidate.as_ptr(), self.argv.as_ptr(), envp) };
            Err(io::Error::last_os_error())
        });
        match failed {
            Err(error) => error,
            Ok(never) => match never {},
        }
    }
}

/// `tried` calls `start` on each of `candidates` in order and returns its first success. On
/// `ENOENT`, `ENOTDIR`, `EACCES`, `ESTALE`, `ENODEV` or `ETIMEDOUT`, the errors after which glibc
/// 2.34's `execvp` continues, the search passes on to the next candidate. Any other error ends
/// the search at its candidate. A search that runs out of candidates fails with `EACCES` if any
/// attempt returned `EACCES`, and with the last candidate's error otherwise; a search with an
/// empty candidate list fails with `ENOENT`. Under [`Overlong::Refused`], a sole overlong entry gives an empty list. `tried` applies its pass-on rule on every
/// C library: musl's `execvp` continues after `ENOENT`, `ENOTDIR` and `EACCES`
/// alone, so under musl a search passes on after `ESTALE`, `ENODEV` and `ETIMEDOUT` where that
/// library's own search ends.
///
/// [`Image::exec`] calls `tried` in a forked child, so `tried` itself allocates nothing and
/// takes no lock, and the `start` passed there is async-signal-safe.
fn tried<T>(
    candidates: &[CString],
    mut start: impl FnMut(&CString) -> io::Result<T>,
) -> io::Result<T> {
    let mut denied = false;
    let mut last = io::Error::from_raw_os_error(libc::ENOENT);
    for candidate in candidates {
        match start(candidate) {
            Ok(started) => return Ok(started),
            Err(error) => last = error,
        }
        match last.raw_os_error() {
            Some(libc::EACCES) => denied = true,
            Some(libc::ENOENT | libc::ENOTDIR | libc::ESTALE | libc::ENODEV | libc::ETIMEDOUT) => {}
            _ => return Err(last),
        }
    }
    if denied {
        Err(io::Error::from_raw_os_error(libc::EACCES))
    } else {
        Err(last)
    }
}

/// This crate's `crt-static` flag, which the tools' executable and the test executable `tools` each assert equal to their own.
pub const CRT_STATIC: bool = cfg!(target_feature = "crt-static");

/// `spawns` holds where glibc `version` starts a command through `posix_spawn` and hands no file
/// to a shell: from 2.28, and from 2.29 for a working directory, which `directed` tells. The
/// standard library uses `posix_spawn` from 2.24, and the `posix_spawnp` of 2.24 to 2.27 runs a
/// file the kernel refuses with `ENOEXEC` by `/bin/sh`. No other text holds.
#[cfg(any(test, target_env = "gnu"))]
pub(crate) fn spawns(version: &str, directed: bool) -> bool {
    let mut parts = version.split('.').map(|part| part.parse::<u32>().ok());
    let read = parts.next().flatten().zip(parts.next().flatten());
    read.is_some_and(|read| read >= if directed { (2, 29) } else { (2, 28) })
}

/// `spawnable` checks whether the glibc version, linkage, and working directory permit
/// `posix_spawn` with `ENOEXEC` propagation. A `pre_exec` hook can still force `fork`. `version`
/// must be valid UTF-8 and satisfy [`spawns`]. `command` must inherit the working directory when
/// `linked` indicates a
/// statically linked glibc, in which the library finds no change of directory for the spawn.
/// `linked` is [`CRT_STATIC`]; it remains `false` when linker arguments alone select static linking.
#[cfg(any(test, target_env = "gnu"))]
fn spawnable(version: &std::ffi::CStr, linked: bool, command: &Command) -> bool {
    let directed = command.get_current_dir().is_some();
    !(directed && linked) && version.to_str().is_ok_and(|text| spawns(text, directed))
}

/// `spawned` starts `program` and returns its child. A program that holds a `/` is the one file
/// tried. Any other nonempty program is searched along the child's `PATH`: each path of
/// [`candidates`] is tried in order by one start of the standard library on a command named by
/// that path, with `program` as `argv[0]`, and [`tried`] passes the search on or ends it at a
/// candidate's error, as it does for the hook of [`exec_last`]. A command named by a path, with
/// no hook, is one the standard library starts through `posix_spawn`, so the search makes no
/// `fork`, and under glibc 2.28 or later, and with a working directory 2.29 or later, a file
/// the kernel refuses with `ENOEXEC` fails the start with `Exec format error` and no shell runs
/// it. On GNU targets, `spawned` selects the hook of [`exec_last`] when `spawnable` returns
/// `false` for the version from `gnu_get_libc_version`, [`CRT_STATIC`], and the command; it
/// selects the hook too on a target whose `target_env` is neither `gnu` nor `musl`. `spawned`
/// then starts the command named by `program`, and the hook tries the same candidates by
/// `execve` behind a `fork`. The hook also covers glibc 2.24–2.27, where `posix_spawnp` can pass
/// a file to `/bin/sh` after `ENOEXEC`. On musl, `spawned` uses the per-candidate search. On the
/// hook path, `spawned` calls `set` once and reports a pre-`execve` error once, including
/// failure to enter the working directory. It returns an error where SIGCHLD is ignored; under
/// `SA_NOCLDWAIT`, the standard library panics if the start fails. The kernel resolves each
/// relative candidate against the
/// working directory `set` gives the child. Each candidate ahead of the one that starts costs one
/// failed start of the library, and a start that fails ahead of its `execve`, as at a working
/// directory that cannot be entered, passes the search on or ends it by the same rule.
///
/// The child's environment starts as the names of `environ`, each with its first value, and holds
/// nothing of this process's own block; `set` may add, replace and remove variables, within the
/// two refusals below. The search reads the first `PATH` of `environ`, or [`default_path`] where
/// it holds none.
///
/// An empty program fails with `ENOENT` before any command is built, which is the kernel's
/// answer for an empty path: the library would start a name without a `/` by a search of its own
/// behind a `fork`.
/// After this function applies its settings and checks, the per-candidate search returns `ENOENT` for an empty list, even if an argument contains a NUL byte.
/// On the hook path the library's startup checks and the child's setup run first, and the hook's empty search then fails with `ENOENT`.
///
/// [`candidates`] applies `overlong` to the list for both the per-candidate search and the hook
/// path.
/// Under [`Overlong::Skipped`], if every search path entry is overlong, [`candidates`] returns `ENAMETOOLONG` before either backend calls `set`.
/// The hook path uses the caller's `overlong` policy; [`exec_last`] uses [`Overlong::Refused`].
///
/// `spawned` calls `set` once on each candidate's command, ahead of its start. On a host where
/// `spawnable` returns `false` for a command with a working directory, it first calls `set` once
/// on a command named by `program`: it starts that command on the hook path when `spawnable`
/// returns `false` for it, and searches the candidates otherwise. `set` gives the
/// command its arguments, streams, working directory, process group and further variables, and
/// leaves its `arg0`, the clearing of its environment and, for a searched program, its `PATH` as
/// they are. A `pre_exec` hook that `set` registers, and a user id, a group id, supplementary
/// groups or a root directory that it sets, moves the library's start to `fork` and `execvp`:
/// the `set` of a caller of `spawned` holds none of them, and [`spawned_hooked`] starts a command
/// whose `set` does.
///
/// # Errors
///
/// `spawned` returns `InvalidInput` for a variable the command sets whose name holds `=` behind
/// its first byte and, for a searched program, for a `PATH` that `set` changed. On the hook path
/// it returns an error of kind `Other` with [`SIGCHLD_IGNORED`] where SIGCHLD is ignored, and
/// the errors of [`exec_last`]. It returns the
/// error of `set`, the errors of [`candidates`], and the error [`tried`] ends the search on.
/// `spawned` returns [`candidates`] errors before the hook path starts. Errors raised during the [`exec_last`] hook propagate through the hook path.
pub(crate) fn spawned(
    program: &OsStr,
    environ: &Environ,
    overlong: Overlong,
    set: &mut dyn FnMut(&mut Command) -> io::Result<()>,
) -> io::Result<Child> {
    started_by(
        program,
        environ,
        overlong,
        set,
        &host_spawns,
        &sigchld_ignored,
    )
}

/// `sigchld_ignored` is the read of SIGCHLD's action on the hook path of [`spawned`]. It returns
/// [`SIGCHLD_IGNORED`] for an ignored SIGCHLD and `Ok(())` for every other read.
fn sigchld_ignored() -> Result<(), String> {
    match refuse_ignored_sigchld() {
        Err(sentence) if sentence == SIGCHLD_IGNORED => Err(sentence),
        _ => Ok(()),
    }
}

/// `spawned_hooked` starts `program` for a `set` that registers `pre_exec` hooks. On every host,
/// `spawned_hooked` calls `set` once on the command named by `program` and then registers the
/// hook of [`exec_last`] with the candidates built under `overlong`. The forked child reaches
/// that hook only after all hooks registered by `set` succeed. The search tries the candidates
/// of [`candidates`] in order by `execve` under the rule of [`tried`], in the working directory
/// `set` gives the child. A file the kernel refuses with `ENOEXEC` ends the search with that
/// error.
///
/// The child's environment, the settings `set` may change and the refusal of a changed `PATH`
/// are those of [`spawned`].
///
/// Every start of `spawned_hooked` forks, and the standard library reads the status of a child
/// whose start fails. `spawned_hooked` therefore reads SIGCHLD's action once through
/// [`refuse_ignored_sigchld`], behind the settings and ahead of the fork, and returns each
/// refusal of that read. The caller keeps the action it read through the child's reap.
///
/// # Errors
///
/// `spawned_hooked` returns `ENOENT` for an empty program, the errors of [`candidates`] ahead of
/// the settings, the error of `set`, `InvalidInput` for a variable name that holds `=` behind its
/// first byte and for a changed `PATH` of a searched program, an error of kind `Other` with
/// [`SIGCHLD_IGNORED`], with [`SIGCHLD_NOCLDWAIT`] or with the sentence of an action that cannot
/// be read, the errors of [`exec_last`], and the error the child's search ends on.
pub(crate) fn spawned_hooked(
    program: &OsStr,
    environ: &Environ,
    overlong: Overlong,
    set: &mut dyn FnMut(&mut Command) -> io::Result<()>,
) -> io::Result<Child> {
    let hooked = &|_: &Command| false;
    started_by(
        program,
        environ,
        overlong,
        set,
        hooked,
        &refuse_ignored_sigchld,
    )
}

fn host_spawns(command: &Command) -> bool {
    #[cfg(target_env = "gnu")]
    {
        // SAFETY: `gnu_get_libc_version` returns a NUL-terminated text of static lifetime.
        let version = unsafe { std::ffi::CStr::from_ptr(libc::gnu_get_libc_version()) };
        spawnable(version, CRT_STATIC, command)
    }
    #[cfg(not(target_env = "gnu"))]
    {
        let _ = command;
        cfg!(target_env = "musl")
    }
}

/// `started_by` is [`spawned`] with its detection and its read of SIGCHLD handed in: `spawns`
/// holds for a command that meets the host and working-directory requirements for `posix_spawn`
/// to report `ENOEXEC` directly, and `refused` returns the sentence of a SIGCHLD action under
/// which the hook path makes no fork. `started_by` calls `refused` behind the settings.
fn started_by(
    program: &OsStr,
    environ: &Environ,
    overlong: Overlong,
    set: &mut dyn FnMut(&mut Command) -> io::Result<()>,
    spawns: &dyn Fn(&Command) -> bool,
    refused: &dyn Fn() -> Result<(), String>,
) -> io::Result<Child> {
    if program.is_empty() {
        return Err(io::Error::from_raw_os_error(libc::ENOENT));
    }
    let path = crate::environ::get(environ, "PATH").map(OsString::as_os_str);
    let searched = !program.as_bytes().contains(&b'/');
    let list = candidates(program, path, overlong)?;
    let mut settled = |file: &OsStr| -> io::Result<Command> {
        let mut command = Command::new(file);
        command.arg0(program).env_clear();
        crate::environ::give(&mut command, environ);
        set(&mut command)?;
        let mut held = None;
        for (name, value) in command.get_envs() {
            if value.is_some() {
                crate::environ::named(name)?;
            }
            if name == "PATH" {
                held = value;
            }
        }
        if searched && held != path {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                crate::environ::PATH_CHANGED,
            ));
        }
        Ok(command)
    };
    // The detection reads one setting of a command, its working directory, which narrows what
    // it admits: a host that admits a command with one admits every command and takes the search.
    if !spawns(Command::new(program).current_dir("/")) {
        let mut command = settled(program)?;
        if !spawns(&command) {
            refused().map_err(io::Error::other)?;
            hooked(&mut command, Environment::Cleared, overlong)?;
            return command.spawn();
        }
    }
    if list.is_empty() {
        settled(program)?;
    }
    let mut fault = None;
    let started = tried(&list, |candidate| {
        match settled(OsStr::from_bytes(candidate.as_bytes())) {
            Ok(mut command) => command.spawn(),
            Err(error) => {
                fault = Some(error);
                Err(io::ErrorKind::InvalidInput.into())
            }
        }
    });
    fault.map_or(started, Err)
}

/// `inherited` is the environment block of the calling process, which a forked child holds as its
/// own copy.
fn inherited() -> *const *const libc::c_char {
    unsafe extern "C" {
        static mut environ: *const *const libc::c_char;
    }
    // SAFETY: `environ` is the C library's pointer to the process's environment block; the read
    // copies one pointer, and the forked child that calls this has one thread.
    unsafe { environ }
}

/// `exec_last` registers on `command` a final `pre_exec` hook that calls `execve`, so a start of
/// `command` reports the raw OS error from the hook's search as the spawn error. The kernel's
/// `ENOEXEC` for an executable text file with no `#!` line is `Exec format error`. glibc's
/// `execvp` invokes `/bin/sh` on `ENOEXEC`; the standard library reaches `execvp` only if all
/// hooks return `Ok(())`, and this hook returns an error or replaces the process. `exec_last`
/// registers the hook on every C library, so a start behind it tries the candidates of
/// [`candidates`] by the rule of [`tried`] on each. The search and the hook were run on glibc
/// alone; no lane builds a musl target, so every sentence about musl is by the code and the C
/// library's source, by no run.
///
/// Callers register their other hooks on `command`, and set its program, arguments and
/// environment, before calling `exec_last`, and call it once per `Command`, directly ahead of
/// the start. The image holds what `command` held at the call: a program, an argument or a
/// variable set after the call stays out of the image the child starts. A hook registered after
/// the call is skipped, since this hook replaces the process or returns its error. After a
/// second call on one command, the first call's image is the one that starts. Each earlier hook
/// runs before the `execve`, in registration order, after the standard library has set the
/// child's standard streams, working directory and process group.
///
/// `exec_last` builds the hook's `execve` image from `command` and `environment`: the program,
/// the arguments and the environment. `argv[0]` is the command's program, and `exec_last`
/// refuses a command whose `arg0` differs from it. The image carries the environment because the
/// standard library installs a child's environment after the hooks have run. `environment`
/// determines the base environment, and `exec_last` refuses a command whose own clearing differs
/// from it; the image applies the command's sets and removals to the base and holds one entry per
/// name, ordered by the names' bytes. When `environment` is [`Environment::Inherited`] and
/// `command` leaves the environment unchanged, the child uses the inherited block.
///
/// The search follows glibc 2.34's `execvp` except in the three places the doc of [`candidates`]
/// names (the join behind an entry that ends in a `/`, the empty entry, an overlong entry ahead
/// of the last) and in the refusal of a name of more than `NAME_MAX` bytes that its Errors
/// section names, and uses the child's `PATH`. A program that is empty or holds a `/` is the one
/// candidate. For any other program, the parent appends the program name to each entry shorter
/// than `PATH_MAX` bytes of the child's `PATH`, or of [`default_path`] where the child has none
/// (the value `confstr` gives for `_CS_PATH`, and musl's own list under musl), and inserts a `/` between them only for an entry that
/// lacks a trailing `/`, as Python's `subprocess` joins an entry and a bare program name, where
/// glibc's `execvp` appends one more `/` even when the entry already ends in `/`; an empty entry
/// gives `./` and the program name, which names the file of that name in the working directory.
/// An entry of `PATH_MAX` bytes or more is refused where another entry follows it
/// and adds no candidate where it is the last, which is the one way the candidate list can be
/// empty. The kernel reads a relative candidate against the child's
/// working directory, which the standard library has set before the hook runs. Before the fork,
/// the parent constructs the candidate paths regardless of file existence. The child tries the
/// candidates in order until `execve` succeeds, an error ends the search, or the candidates run
/// out. On `ENOENT`, `ENOTDIR`, `EACCES`, `ESTALE`, `ENODEV` or `ETIMEDOUT`, the errors after
/// which glibc 2.34's `execvp` continues, the child tries the next candidate. Any other error
/// immediately becomes the spawn error. A search that runs out of candidates fails with `EACCES`
/// if any attempt returned `EACCES`, and with the last candidate's error otherwise; a search
/// with an empty candidate list, for a program within `NAME_MAX` bytes, fails with `ENOENT`,
/// the hook's own result.
///
/// # Errors
///
/// `exec_last` returns `InvalidInput` for a command whose `arg0` differs from its program, for a
/// command whose clearing differs from `environment` and for a NUL byte in a variable's name or
/// value, for a searched program whose search path holds an entry of `PATH_MAX` bytes or more
/// ahead of its last, `ENAMETOOLONG` for a searched program of more than `NAME_MAX` bytes, and the errors of
/// [`shown`] and [`default_path`]. Each of these errors leaves the hook list unchanged. A NUL
/// byte in the program or in an argument reaches `exec_last` replaced by the standard library,
/// which refuses the command at its start; for a command that holds such an argument and a
/// searched program of more than `NAME_MAX` bytes, `exec_last` returns `ENAMETOOLONG` first.
pub(crate) fn exec_last(command: &mut Command, environment: Environment) -> io::Result<()> {
    hooked(command, environment, Overlong::Refused)
}

fn hooked(command: &mut Command, environment: Environment, overlong: Overlong) -> io::Result<()> {
    agreed(command, environment)?;
    let image = Image::of(command, environment, overlong)?;
    // SAFETY: the hook runs in the forked child and calls `Image::exec` alone, which calls
    // `execve` and reads `errno`, both async-signal-safe, allocates nothing, takes no lock and
    // has no panicking path. The image was built before the fork and the child only reads it;
    // the closure owns it, and the path that returns the error drops only errors that hold a raw
    // code and no allocation. The caller
    // registers the hook last, so `execve` replaces the child's image after all earlier hooks
    // have run.
    unsafe {
        command.pre_exec(move || Err(image.exec()));
    }
    Ok(())
}

/// `exit_code` is the child's exit status, or the negated number of the signal that ended it.
pub(crate) fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|signal| -signal))
        .expect("an exited child has a code or a signal")
}

/// `exited_within` polls the child for its exit as [`polled`] does, with a pause that grows to [`POLL`],
/// and returns its status: a status or an error of the poll comes first, and only a poll that finds the
/// child running leads to the check of `limit` and of `interrupt`, either of which ends the wait with
/// `Ok(None)`.
///
/// # Errors
///
/// The wait fails.
pub(crate) fn exited_within(
    child: &mut Child,
    limit: Duration,
    interrupt: Option<&Interrupt>,
) -> io::Result<Option<ExitStatus>> {
    let recorded = || interrupt.is_some_and(|interrupt| interrupt.recorded().is_some());
    polled(limit, POLL, &recorded, || child.try_wait())
}

/// `exited_by` polls until the child exits or the monotonic instant `cutoff` passes, and returns its
/// status. With `cutoff` set to `None`, it polls until the child exits. The first poll runs before
/// the clock is read, so a child that has exited is reported even past the cutoff.
///
/// # Errors
///
/// `exited_by` propagates the first error from `child.try_wait()`.
pub(crate) fn exited_by(
    child: &mut Child,
    cutoff: Option<Instant>,
) -> io::Result<Option<ExitStatus>> {
    polled_until(cutoff, POLL, &|| false, || child.try_wait())
}

/// The refusal of a tool started with SIGCHLD ignored: the kernel then reaps each child as it ends, so
/// every wait fails once the child has run and the child's outcome is unknown.
pub(crate) const SIGCHLD_IGNORED: &str = "SIGCHLD is ignored, so the child's exit cannot be read";

/// `refuse_ignored_sigchld` is the refusal of a start with SIGCHLD ignored. A tool that starts children
/// through this module calls it before its first child starts and ends the run with the returned sentence
/// by its own refusal.
///
/// # Errors
///
/// The sentence [`sigchld_refusal`] gives, or that of a disposition that cannot be read.
pub(crate) fn refuse_ignored_sigchld() -> Result<(), String> {
    match action(libc::SIGCHLD) {
        Ok((handler, flags)) => sigchld_refusal(handler, flags),
        Err(error) => Err(format!("SIGCHLD's disposition cannot be read: {error}")),
    }
}

/// The refusal of a start whose SIGCHLD action carries `SA_NOCLDWAIT`: the kernel then reaps each child
/// as it ends, as it does for an ignored SIGCHLD.
pub(crate) const SIGCHLD_NOCLDWAIT: &str =
    "SIGCHLD carries SA_NOCLDWAIT, so the child's exit cannot be read";

/// `sigchld_refusal` judges one read of SIGCHLD's action.
///
/// # Errors
///
/// [`SIGCHLD_IGNORED`] for an ignored action, else [`SIGCHLD_NOCLDWAIT`] for one with `SA_NOCLDWAIT`.
pub(crate) fn sigchld_refusal(
    handler: libc::sighandler_t,
    flags: libc::c_int,
) -> Result<(), String> {
    if handler == libc::SIG_IGN {
        return Err(SIGCHLD_IGNORED.to_owned());
    }
    if flags & libc::SA_NOCLDWAIT != 0 {
        return Err(SIGCHLD_NOCLDWAIT.to_owned());
    }
    Ok(())
}

/// The state of a child that leads its process group, read from `/proc/<pid>/stat` without reaping it,
/// or from the kernel: outside a stop, [`held`] checks the PID when the state file is missing or
/// holds a released task's record. [`stop_group`] checks its process descriptor behind each read,
/// regardless of what the file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Leader {
    /// A state other than `Z`, or `Z` while another thread of the process still runs. A child that this
    /// process traces and that stops reads so too, whatever stops it.
    Running,
    /// The state `Z` with one thread left: the process exited and is held unreaped, so its id still names
    /// its group.
    Exited,
    /// A wait outside this module reaped the leader. Outside a stop: the state file is missing or
    /// holds a released task's record and the kernel holds no such child of this process, or the
    /// record names another parent. Inside [`stop_group`]: the stop's identity answers
    /// [`Held::Gone`], whatever the state file holds. A record that names another parent while the
    /// identity reads the leader as running or ended ends the stop with an `InvalidData` error.
    Reaped,
}

/// `parsed` reads `stat` as the `/proc/<pid>/stat` record of the group leader `pid`, a child of `parent`.
/// `parsed` takes the last `)` as the end of the command name because the name can contain spaces and
/// parentheses. The state follows the last `)`. Offsets 1, 2 and 17 after the state identify the parent,
/// the process group and the thread count. A leader whose main thread ended reads `Z` while other threads
/// run, so `Z` with one thread is an exited process. A record that names another parent is
/// [`Leader::Reaped`]: the leader was reaped outside the stop and its id taken by another process.
/// When a released task's record gives parent `0` and process group `-1`, [`leader_under`] calls
/// [`held`] with `pid`.
///
/// # Errors
///
/// `parsed` returns an error if it cannot locate a one-byte state after the command name, the parent PID,
/// process group ID or thread count fails to parse as `u64`, or the process group ID differs from `pid`.
fn parsed(stat: &[u8], pid: u32, parent: u32) -> Result<Leader, String> {
    let close = stat
        .iter()
        .rposition(|&byte| byte == b')')
        .ok_or("holds no command name")?;
    let rest = stat[close + 1..]
        .strip_prefix(b" ")
        .ok_or("holds no state field")?;
    let fields: Vec<&[u8]> = rest.split(|&byte| byte == b' ').collect();
    let number = |at: usize| {
        let field = fields.get(at)?;
        std::str::from_utf8(field)
            .ok()?
            .trim_end()
            .parse::<u64>()
            .ok()
    };
    let state = match fields.first() {
        Some(&[state]) => state,
        _ => return Err("holds no state field".to_owned()),
    };
    let named = number(1).ok_or("holds no parent")?;
    if named != u64::from(parent) {
        return Ok(Leader::Reaped);
    }
    let group = number(2).ok_or("holds no process group")?;
    if group != u64::from(pid) {
        return Err(format!(
            "names the process group {group}, so the child leads no group of its own"
        ));
    }
    let threads = number(17).ok_or("holds no thread count")?;
    Ok(if *state == b'Z' && threads <= 1 {
        Leader::Exited
    } else {
        Leader::Running
    })
}

/// `Unread` covers read failures for the procfs view or leader record and validation failures for
/// either. `error` names the file. `code` is the raw OS error code of a failed call, which an
/// `io::Error` built from a kind and a text loses, and `None` for a validation failure.
/// [`leader_through`] reads `code` to recognize descriptor exhaustion.
struct Unread {
    error: io::Error,
    code: Option<i32>,
}

impl Unread {
    fn lacked_descriptor(&self) -> bool {
        matches!(self.code, Some(libc::EMFILE | libc::ENFILE))
    }
}

fn at(path: &Path, error: &io::Error) -> Unread {
    let text = format!("{}: {error}", path.display());
    Unread {
        error: io::Error::new(error.kind(), text),
        code: error.raw_os_error(),
    }
}

/// `own_view` returns `Ok` when the `NStgid` line of `<root>/self/status` holds one id, `own`. One id
/// there means the procfs at `root` is that of the PID namespace this process lives in, so the ids it
/// shows are the ids this process signals and waits for.
///
/// # Errors
///
/// `own_view` returns an error if `<root>/self/status` cannot be read, as when `/proc` is not mounted, or
/// its `NStgid` line is missing or holds anything other than the one id `own`.
pub(crate) fn own_view(root: &Path, own: u32) -> io::Result<()> {
    viewed(root, own).map_err(|unread| unread.error)
}

/// `viewed` is [`own_view`] with the raw OS error code of a failed read of `<root>/self/status`
/// kept beside the error.
///
/// `O_NONBLOCK` lets `viewed` open a FIFO at `<root>/self/status` even when the FIFO has no writer.
fn viewed(root: &Path, own: u32) -> Result<(), Unread> {
    let path = root.join("self/status");
    let read = || {
        let mut file = fs::File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(&path)?;
        if !file.metadata()?.is_file() {
            let text = "it is no regular file";
            return Err(io::Error::new(io::ErrorKind::InvalidData, text));
        }
        let mut status = Vec::new();
        file.read_to_end(&mut status)?;
        Ok(status)
    };
    let status = read().map_err(|error| at(&path, &error))?;
    let single = status
        .split(|&byte| byte == b'\n')
        .find_map(|line| line.strip_prefix(b"NStgid:"))
        .and_then(|ids| {
            let mut ids = ids
                .split(u8::is_ascii_whitespace)
                .filter(|id| !id.is_empty());
            let first = ids.next()?;
            ids.next().is_none().then_some(first)
        })
        .and_then(|id| std::str::from_utf8(id).ok()?.parse::<u32>().ok());
    if single == Some(own) {
        return Ok(());
    }
    let error = io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "{} holds no NStgid line of the one id {own}, so /proc shows another PID namespace",
            path.display()
        ),
    );
    Err(Unread { error, code: None })
}

/// What the kernel holds of a child of this process, as [`held`] reads it by the id and as the
/// identity of a stop reads it through its process descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    /// `ECHILD`: the kernel holds no such child of this process, as after the child's reap.
    Gone,
    /// The child has no end to report. A child in a signal stop or in a ptrace stop reads so.
    Running,
    /// The child ended and is held unreaped: its exit code, or the negated number of the signal that
    /// ended it.
    Ended(i32),
}

/// `held` asks the kernel for the child `pid` of this process and leaves it unreaped: one `waitid` on
/// the id with `WEXITED | WNOHANG | WNOWAIT`, called again where a signal interrupts it, so the answer
/// is the kernel's own where a procfs hides the child. [`Held::Gone`] is `ECHILD`; [`Held::Running`] is
/// a child with no end to report, a child in a signal stop or in a ptrace stop included;
/// [`Held::Ended`] carries the exit code of a child that exited and the negated number of the signal
/// that ended one. The child's status stays for its reaper, so a wait behind this read returns it.
///
/// The id alone names the process at each call. The answer describes the caller's child while the
/// caller holds that child unreaped. Once a wait has reaped that child the kernel can give its id
/// to another process: `held` then reads [`Held::Gone`], or the state of another child of this
/// process that took the id. [`stop_group`] asks the same question through a process descriptor
/// it opens at its entry, whose answer describes the process that stood at the id at that open.
///
/// Two calls of the stop pass an id whose child may be reaped: [`Identity::of`] where the open
/// fails with `ESRCH`, `EINVAL` or `ENOENT`, and [`stop_opened`] where it fails with `EMFILE`,
/// `ENFILE` or `ENOMEM`. There [`Held::Gone`] shows that the id names no child of this process
/// that this wait reports. [`Held::Running`] and [`Held::Ended`] establish that the id names a
/// child, which may differ from the leader: [`Identity::of`] refuses the stop, and [`stop_by_id`]
/// requests SIGKILL for the group the id names. If `held(pid)` returns `Err(_)`, [`Identity::of`]
/// refuses the stop and [`stop_by_id`] returns before its first signal.
///
/// # Errors
///
/// `waitid` fails with an error other than `ECHILD` or `EINTR`.
pub(crate) fn held(pid: u32) -> io::Result<Held> {
    waited(libc::P_PID, pid, libc::WNOHANG)
}

/// `waited` asks `waitid` for the child that `kind` and `id` name, with `WEXITED | WNOWAIT` and
/// `wait`, and leaves the child unreaped. With `WNOHANG` as `wait` it answers at once; with `0` it
/// answers once the child has an end or a ptrace stop to report. It calls `waitid` again where a
/// signal interrupts it.
///
/// # Errors
///
/// `waitid` fails with an error other than `ECHILD` or `EINTR`.
fn waited(kind: libc::idtype_t, id: libc::id_t, wait: libc::c_int) -> io::Result<Held> {
    loop {
        match answered(kind, id, wait) {
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
            answer => return answer,
        }
    }
}

/// `answered` makes one `waitid` call with the options of [`waited`] and returns `EINTR` to the
/// caller. [`waited`] retries on every `EINTR`.
///
/// # Errors
///
/// `waitid` fails with an error other than `ECHILD`.
pub(crate) fn answered(
    kind: libc::idtype_t,
    id: libc::id_t,
    wait: libc::c_int,
) -> io::Result<Held> {
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a pointer to a
    // local that outlives the call; `si_status` reads the field `waitid` set for a child, or the
    // zero it left.
    let (found, signal, code, status) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let options = libc::WEXITED | libc::WNOWAIT | wait;
        let found = libc::waitid(kind, id, &mut info, options);
        (found, info.si_signo, info.si_code, info.si_status())
    };
    if found == 0 {
        return Ok(reported(signal, code, status));
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ECHILD) {
        return Ok(Held::Gone);
    }
    Err(error)
}

/// `reported` reads the `si_signo`, `si_code` and `si_status` that a `waitid` left for a child. A
/// zero `si_signo`, which `waitid` leaves only under `WNOHANG`, is a child with nothing to report.
/// `CLD_EXITED` carries the exit code, and
/// `CLD_KILLED` and `CLD_DUMPED` the number of the signal that ended the child. Every other code is a
/// child that stopped or continued: the kernel reports a ptrace stop of a child this process traces
/// under `WEXITED` alone.
fn reported(signal: libc::c_int, code: libc::c_int, status: libc::c_int) -> Held {
    match code {
        _ if signal == 0 => Held::Running,
        libc::CLD_EXITED => Held::Ended(status),
        libc::CLD_KILLED | libc::CLD_DUMPED => Held::Ended(-status),
        _ => Held::Running,
    }
}

/// `leader` reads the state of the group leader `pid`, a child of this process, from
/// `/proc/<pid>/stat` after [`own_view`] confirms that `/proc` is this process's view. A record that
/// names another parent is [`Leader::Reaped`]. Where the state file is missing, as after a reap or in a
/// procfs that hides the processes of another user, [`held`] gives the state: a child the kernel still
/// holds reads as running or exited, and one it holds no longer as [`Leader::Reaped`]. [`held`] also
/// gives the state where the record is that of a task the kernel has released, with parent `0` and
/// process group `-1`.
///
/// # Errors
///
/// `leader` returns an error if [`own_view`] fails, the read of the state file fails other than with
/// `ENOENT` or `ESRCH`, [`parsed`] refuses the record, or [`held`] fails behind a missing file or a
/// released task's record. Each error of a file names the path it concerns and a failed read keeps
/// its kind.
pub(crate) fn leader(pid: u32) -> io::Result<Leader> {
    leader_under(Path::new("/proc"), pid, std::process::id())
}

/// `leader_under` is [`leader`] with `root` as the procfs and `own` as this process's id. Behind a
/// missing state file or a released task's record [`held`] asks the kernel of this process, whatever
/// `root` and `own` are.
///
/// Both the file and [`held`] go by `pid`, so each answer describes the process that `pid` names at
/// that call: the caller's child while the caller holds it unreaped as its only waiter, and
/// otherwise possibly another child of this process that took the id. [`stop_group`] reads its
/// leader through `leader_through`, which checks each read against the stop's process descriptor.
fn leader_under(root: &Path, pid: u32, own: u32) -> io::Result<Leader> {
    Ok(
        match record(root, pid, own).map_err(|unread| unread.error)? {
            Some(state) => state,
            None => kept(held(pid)?),
        },
    )
}

/// `record` reads the state of the group leader `pid`, a child of the process `own`, from
/// `<root>/<pid>/stat` after [`viewed`] admits `root`, as [`parsed`] judges the record. `None` is a
/// state file that is missing, or the record of a task the kernel has released: neither shows a
/// state. `record` opens the file by `pid`, so the record describes the process that `pid` names at
/// the read.
///
/// # Errors
///
/// [`viewed`] fails, the read fails other than with `ENOENT` or `ESRCH`, or [`parsed`] refuses the
/// record.
fn record(root: &Path, pid: u32, own: u32) -> Result<Option<Leader>, Unread> {
    viewed(root, own)?;
    let path = root.join(pid.to_string()).join("stat");
    let hidden =
        |error: &io::Error| matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH));
    match fs::read(&path) {
        Ok(stat) if released_task(&stat) => Ok(None),
        Ok(stat) => parsed(&stat, pid, own).map(Some).map_err(|reason| {
            let text = format!("{} {reason}", path.display());
            let error = io::Error::new(io::ErrorKind::InvalidData, text);
            Unread { error, code: None }
        }),
        Err(error) if hidden(&error) => Ok(None),
        Err(error) => Err(at(&path, &error)),
    }
}

fn kept(held: Held) -> Leader {
    match held {
        Held::Gone => Leader::Reaped,
        Held::Running => Leader::Running,
        Held::Ended(_) => Leader::Exited,
    }
}

/// `released_task` holds for the stat record of a task the kernel has released: the fields after the
/// command name give the parent as `0` and the process group as `-1`, the values the kernel prints
/// once the task's signal state is gone. The id of such a record can name another task by the next
/// read, as when another thread of the leader's process called `exec` and took the leader's id.
fn released_task(stat: &[u8]) -> bool {
    let close = stat.iter().rposition(|&byte| byte == b')');
    let rest = close.map_or(&[][..], |close| &stat[close + 1..]);
    let mut fields = rest.split(|&byte| byte == b' ').skip(2);
    fields.next() == Some(b"0") && fields.next() == Some(b"-1")
}

/// `polled` calls `step` first and returns its value or its error. Only after `step` returns `Ok(None)`
/// does it read the limit on the monotonic clock and then `ended`, and it returns `Ok(None)` when either
/// holds; otherwise it pauses for a time that starts at [`FIRST_PAUSE`], doubles up to `cap` and is cut to
/// the time left, and calls `step` again, so one more call runs at the limit and its value is returned.
/// The length of one call of `step` has no bound.
///
/// A `limit` that the monotonic clock cannot add to its reading, such as `Duration::MAX`, is no limit:
/// `polled` then returns a value or an error of `step`, or `Ok(None)` once `ended` holds.
pub(crate) fn polled<T>(
    limit: Duration,
    cap: Duration,
    ended: &dyn Fn() -> bool,
    step: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    polled_until(Instant::now().checked_add(limit), cap, ended, step)
}

/// `polled_until` is [`polled`] with the limit an instant of the monotonic clock, `None` for none.
fn polled_until<T>(
    cutoff: Option<Instant>,
    cap: Duration,
    ended: &dyn Fn() -> bool,
    step: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    polled_while(&until(cutoff), cap, ended, step)
}

fn until(cutoff: Option<Instant>) -> impl Fn() -> Option<Duration> {
    move || cutoff.map(|cutoff| cutoff.saturating_duration_since(Instant::now()))
}

/// The closure measures elapsed time from the call to `within`. Subtracting elapsed time from `limit`
/// supports durations whose deadlines would exceed the range of `Instant`.
fn within(limit: Duration) -> impl Fn() -> Option<Duration> {
    let start = Instant::now();
    move || Some(limit.saturating_sub(start.elapsed()))
}

/// `polled_while` is [`polled`] with `left` giving the time left to the limit, `None` for no limit,
/// and with the error of `step` as its own.
fn polled_while<T, E>(
    left: &dyn Fn() -> Option<Duration>,
    cap: Duration,
    ended: &dyn Fn() -> bool,
    mut step: impl FnMut() -> Result<Option<T>, E>,
) -> Result<Option<T>, E> {
    let mut pause = FIRST_PAUSE.min(cap);
    loop {
        if let Some(value) = step()? {
            return Ok(Some(value));
        }
        let left = left();
        if left == Some(Duration::ZERO) || ended() {
            return Ok(None);
        }
        thread::sleep(left.map_or(pause, |left| pause.min(left)));
        pause = (pause * 2).min(cap);
    }
}

/// `leader_left_within` reads the state of the leader `pid` until it leaves [`Leader::Running`], `limit`
/// passes or `ended` holds, at the pauses of [`polled`] up to `cap`, and returns the last state read. It
/// reaps nothing.
///
/// A `limit` that the monotonic clock cannot add to its reading, such as `Duration::MAX`, is no limit:
/// the wait then ends when the leader leaves [`Leader::Running`], when `ended` holds or when a read
/// fails. [`stop_group`] refuses the same value as a grace or as a reap's bound.
///
/// # Errors
///
/// A read of the state fails as [`leader`] states.
pub(crate) fn leader_left_within(
    pid: u32,
    limit: Duration,
    cap: Duration,
    ended: &dyn Fn() -> bool,
) -> io::Result<Leader> {
    leader_left_by(pid, Instant::now().checked_add(limit), cap, ended)
}

/// `leader_left_by` is [`leader_left_within`] with the limit an instant of the monotonic clock, `None`
/// for none, so a wait whose budget counts from an earlier reading ends at that reading plus the budget.
/// A leader that this process traces and that stops reads as [`Leader::Running`], so a wait with no
/// limit polls on while the leader stays stopped and `ended` returns false.
///
/// # Errors
///
/// A read of the state fails as [`leader`] states.
pub(crate) fn leader_left_by(
    pid: u32,
    cutoff: Option<Instant>,
    cap: Duration,
    ended: &dyn Fn() -> bool,
) -> io::Result<Leader> {
    let own = std::process::id();
    left_while(&until(cutoff), cap, ended, || {
        leader_under(Path::new("/proc"), pid, own)
    })
}

/// `left_while` calls `read` until it gives a state other than [`Leader::Running`], the time `left`
/// gives is spent or `ended` holds, at the pauses of [`polled`] up to `cap`, and returns the last
/// state read.
fn left_while<E>(
    left: &dyn Fn() -> Option<Duration>,
    cap: Duration,
    ended: &dyn Fn() -> bool,
    mut read: impl FnMut() -> Result<Leader, E>,
) -> Result<Leader, E> {
    let left = polled_while(left, cap, ended, || {
        Ok(Some(read()?).filter(|&state| state != Leader::Running))
    })?;
    Ok(left.unwrap_or(Leader::Running))
}

/// `signal_group` sends `signal` to the process group `group` and returns false when no member is left.
///
/// # Errors
///
/// `killpg` fails with an error other than `ESRCH`.
fn signal_group(group: libc::pid_t, signal: i32) -> io::Result<bool> {
    // SAFETY: `killpg` takes two integers and touches no memory of the caller.
    if unsafe { libc::killpg(group, signal) } == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        return Ok(false);
    }
    Err(error)
}

/// When an [`Identity`] answers a question about its leader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    /// At once: a leader with no end to report reads as [`Held::Running`].
    Now,
    /// Once the leader has an end or a ptrace stop to report, with no bound on the wait.
    AtEnd,
}

impl Asked {
    /// The option that `waitid` takes for the question beside `WEXITED | WNOWAIT`: `WNOHANG` for
    /// [`Asked::Now`].
    fn wait(self) -> libc::c_int {
        match self {
            Self::Now => libc::WNOHANG,
            Self::AtEnd => 0,
        }
    }
}

/// Why [`Identity::of`] made no identity.
#[derive(Debug)]
enum Unheld {
    /// `pidfd_open` failed with `EMFILE`, `ENFILE` or `ENOMEM`: the process or the system has no
    /// descriptor or no memory for the identity. The value is the open's own error.
    Scarce(io::Error),
    /// Every other failure, as the error [`unstopped`] words.
    Refused(io::Error),
}

/// One argument of the C library's variadic `syscall` as this module passes it: a long word. Each
/// raw call passes six, the number musl's `syscall` reads.
type Word = libc::c_long;

/// A zero argument: a flag word with no flag set, an absent `siginfo_t` pointer, or an argument
/// past those the kernel's call reads.
const ZERO: Word = 0;

/// `pidfd` opens a close-on-exec process descriptor on `pid` with `pidfd_open`.
///
/// # Errors
///
/// The kernel's error, or an error of kind `Other` for a returned 0 unless [`zero_names`] reads
/// descriptor 0 as a process descriptor of `pid`.
pub(crate) fn pidfd(pid: u32) -> io::Result<OwnedFd> {
    let id = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
    // SAFETY: `pidfd_open` takes a process id and a flag word by value and touches no memory of the
    // caller. The arguments are six long words for musl's `syscall`; the kernel's `pidfd_open`
    // reads the first two.
    let opened = unsafe {
        libc::syscall(
            libc::SYS_pidfd_open,
            Word::from(id),
            ZERO,
            ZERO,
            ZERO,
            ZERO,
            ZERO,
        )
    };
    if opened < 0 {
        return Err(io::Error::last_os_error());
    }
    let opened = RawFd::try_from(opened).expect("a descriptor fits an int");
    if opened == 0 && !zero_names(pid) {
        // A returned 0 may refer to an existing descriptor, so `pidfd` leaves it open.
        let text = format!("pidfd_open returned 0, and descriptor 0 names no process {pid}");
        return Err(io::Error::other(text));
    }
    // SAFETY: `pidfd_open` returned `opened`. If `opened == 0`, `zero_names(pid)` identified the
    // descriptor as a process descriptor of `pid`. The result alone owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(opened) })
}

const RECORD_BYTES: u64 = 4096;

/// `zero_names` checks `/proc/self/fdinfo/0` for exactly one line starting with `Pid:\t` and
/// verifies that its value equals `pid` in decimal. The kernel writes a `Pid:` line for a process
/// descriptor, with the process's id in the PID namespace of that procfs. A failed read and a
/// record of [`RECORD_BYTES`] or more give false.
fn zero_names(pid: u32) -> bool {
    let read = || -> io::Result<Vec<u8>> {
        let file = fs::File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open("/proc/self/fdinfo/0")?;
        if !file.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut record = Vec::new();
        file.take(RECORD_BYTES).read_to_end(&mut record)?;
        Ok(record)
    };
    let Ok(record) = read() else { return false };
    let whole = u64::try_from(record.len()).is_ok_and(|length| length < RECORD_BYTES);
    let mut ids = record
        .split(|&byte| byte == b'\n')
        .filter_map(|line| line.strip_prefix(b"Pid:\t"));
    whole && ids.next() == Some(pid.to_string().as_bytes()) && ids.next().is_none()
}

/// The identity of the leader of one stop: a process descriptor that [`Identity::of`] opens on the
/// child's id as the stop's first act and that closes when the stop returns. The descriptor names
/// the process that stood at the id at the open, whatever process the id names later, so a question
/// or a SIGKILL through it reaches that process alone. A caller that is the child's only waiter
/// from its start through the open can rely on the descriptor naming that child. Reaping the leader
/// permits the kernel to give its id to another process even while the descriptor is open.
///
/// [`Identity::of`] returns `Self(None)` when `open(pid)` fails with `ESRCH`, `EINVAL`, or `ENOENT`
/// and `held(pid)` confirms [`Held::Gone`], or its first question returns [`Held::Gone`]. An empty
/// identity answers locally: [`Identity::state`] returns [`Held::Gone`] and [`Identity::kill`]
/// returns `ESRCH`.
struct Identity(Option<OwnedFd>);

impl Identity {
    /// `of` calls `open(pid)` and checks the leader's state once through the descriptor with
    /// [`Asked::Now`]. `pidfd_open` reports `ESRCH` for an unused id. For a nonleader thread's id,
    /// of this or of another process, and for the id of a reaped leader while a member of its
    /// process group keeps the id in use, it reports `EINVAL`, or `ENOENT` and `ESRCH` from Linux
    /// 6.16. Behind each of the three errors `of` asks [`held`] by the id: [`Held::Gone`] confirms
    /// that no child of this process stands there and gives the empty identity. [`Held::Gone`] from
    /// the first check through the descriptor gives it too.
    ///
    /// # Errors
    ///
    /// [`Unheld::Scarce`] when the open fails with `EMFILE`, `ENFILE` or `ENOMEM`.
    /// [`Unheld::Refused`] when the open fails with another error; when it reports `ESRCH`,
    /// `EINVAL` or `ENOENT` while [`held`] finds a child at the id or fails; or when the first
    /// check fails. A refusal keeps the kind of its cause and says that the group of the leader
    /// `pid` was not stopped. For `ENOSYS` from the open and for `EINVAL` from `waitid` on the
    /// descriptor, it names the minimum kernel of the stop, Linux 5.4.
    fn of(pid: u32, open: &mut dyn FnMut(u32) -> io::Result<OwnedFd>) -> Result<Self, Unheld> {
        let refused =
            |error: &io::Error| Unheld::Refused(unstopped(pid, "pidfd_open", libc::ENOSYS, error));
        let opened = match open(pid) {
            Ok(opened) => opened,
            Err(error) => {
                return match error.raw_os_error() {
                    Some(libc::ESRCH | libc::EINVAL | libc::ENOENT) => match held(pid) {
                        Ok(Held::Gone) => Ok(Self(None)),
                        Ok(Held::Running | Held::Ended(_)) | Err(_) => Err(refused(&error)),
                    },
                    Some(libc::EMFILE | libc::ENFILE | libc::ENOMEM) => Err(Unheld::Scarce(error)),
                    _ => Err(refused(&error)),
                };
            }
        };
        let leader = Self(Some(opened));
        match leader.state(Asked::Now) {
            Ok(Held::Gone) => Ok(Self(None)),
            Ok(Held::Running | Held::Ended(_)) => Ok(leader),
            Err(error) => Err(Unheld::Refused(unstopped(
                pid,
                "waitid on the leader's descriptor",
                libc::EINVAL,
                &error,
            ))),
        }
    }

    /// `state` asks the kernel for the leader and leaves it unreaped: `waitid` on the descriptor
    /// with `WEXITED | WNOWAIT`, adding `WNOHANG` for [`Asked::Now`]. An empty identity returns
    /// [`Held::Gone`] directly. For an open descriptor, `ECHILD` also yields [`Held::Gone`]: the
    /// process of the descriptor is then no unreaped child of this process, as after a reap.
    /// [`Held::Running`] is a leader with no end to report, one in a signal stop or in a ptrace stop
    /// included, so [`Asked::AtEnd`] gives it for a ptrace stop of a leader this process traces.
    ///
    /// # Errors
    ///
    /// `waitid` fails with an error other than `ECHILD` or `EINTR`.
    fn state(&self, asked: Asked) -> io::Result<Held> {
        let Some(descriptor) = &self.0 else {
            return Ok(Held::Gone);
        };
        let id = libc::id_t::try_from(descriptor.as_raw_fd()).expect("an open descriptor");
        waited(libc::P_PIDFD, id, asked.wait())
    }

    /// `kill` sends SIGKILL to the leader with `pidfd_send_signal`. A successful `kill` can also
    /// refer to an ended, unreaped leader.
    ///
    /// # Errors
    ///
    /// An empty identity returns `ESRCH` directly. For an open descriptor, `kill` propagates the
    /// `pidfd_send_signal` error, including `ESRCH` after the leader is reaped.
    fn kill(&self) -> io::Result<()> {
        let Some(descriptor) = &self.0 else {
            return Err(io::Error::from_raw_os_error(libc::ESRCH));
        };
        killed_through(descriptor)
    }
}

/// `killed_through` sends SIGKILL with `pidfd_send_signal` to the process that `descriptor`, a
/// process descriptor, names, whatever process its id names by then.
///
/// # Errors
///
/// The `pidfd_send_signal` error, including `ESRCH` after the process is reaped.
pub(crate) fn killed_through(descriptor: &OwnedFd) -> io::Result<()> {
    // SAFETY: `pidfd_send_signal` takes the descriptor, the signal and the flag word by value and
    // a zero word in the place of its `siginfo_t` pointer, which it reads as absent.
    // `descriptor` stays open across the call. The arguments are six long words for musl's
    // `syscall`; the kernel's `pidfd_send_signal` reads the first four.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            Word::from(descriptor.as_raw_fd()),
            Word::from(libc::SIGKILL),
            ZERO,
            ZERO,
            ZERO,
            ZERO,
        )
    };
    if sent == 0 {
        return Ok(());
    }
    Err(io::Error::last_os_error())
}

/// `RIGHTS_ROOM` counts the `u64` words reserved for one `SCM_RIGHTS` header and one descriptor.
const RIGHTS_ROOM: usize = 4;

/// `sent_own` opens a process descriptor on the calling process, sends it over `socket` as the
/// `SCM_RIGHTS` of a one-byte message and closes its own copy. When `pidfd_open` fails, the
/// message carries the byte alone. It calls `getpid`, `pidfd_open`,
/// `sendmsg` with `MSG_NOSIGNAL` and `close`, each async-signal-safe, and allocates nothing, so
/// a forked child can call `sent_own` before `execve`.
///
/// # Errors
///
/// `sent_own` propagates `sendmsg` errors, including `EPIPE`, and returns `EIO` if `sendmsg`
/// reports success with a byte count other than one.
pub(crate) fn sent_own(socket: RawFd) -> io::Result<()> {
    // SAFETY: `getpid` takes no arguments; `pidfd_open` takes its PID and flags by value. The
    // arguments are six long words for musl's `syscall`; the kernel's `pidfd_open` reads the
    // first two.
    let own = unsafe {
        let id = Word::from(libc::getpid());
        libc::syscall(libc::SYS_pidfd_open, id, ZERO, ZERO, ZERO, ZERO, ZERO)
    };
    let own = RawFd::try_from(own).ok().filter(|own| *own > 0);
    let mut room = [0_u64; RIGHTS_ROOM];
    let mut byte = [0_u8; 1];
    let mut part = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: byte.len(),
    };
    // SAFETY: all-zero bytes are a valid `msghdr`. `part`, `byte` and `room` outlive the send,
    // and `room` holds the header and the one descriptor that `CMSG_SPACE` counts. `sent_own`
    // owns `own` and closes it exactly once after `sendmsg` returns.
    let (sent, error) = unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &raw mut part;
        message.msg_iovlen = 1;
        if let Some(own) = own {
            message.msg_control = room.as_mut_ptr().cast();
            message.msg_controllen = libc::CMSG_SPACE(RawFd::BITS / 8) as _;
            let header = libc::CMSG_FIRSTHDR(&raw const message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(RawFd::BITS / 8) as _;
            libc::CMSG_DATA(header).cast::<RawFd>().write_unaligned(own);
        }
        let sent = libc::sendmsg(socket, &raw const message, libc::MSG_NOSIGNAL);
        let error = io::Error::last_os_error();
        if let Some(own) = own {
            libc::close(own);
        }
        (sent, error)
    };
    if sent == 1 {
        Ok(())
    } else if sent < 0 {
        Err(error)
    } else {
        Err(io::Error::from_raw_os_error(libc::EIO))
    }
}

/// `received` peeks at the message [`sent_own`] sent from the peer of `socket` and returns the
/// close-on-exec process descriptor it carries. The message stays queued for a later call.
/// `None` covers an empty queue, a failed or truncated read and a message of another form.
pub(crate) fn received(socket: &OwnedFd) -> Option<OwnedFd> {
    let mut room = [0_u64; RIGHTS_ROOM];
    let mut byte = [0_u8; 1];
    let mut part = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: byte.len(),
    };
    let flags = libc::MSG_PEEK | libc::MSG_CMSG_CLOEXEC | libc::MSG_DONTWAIT;
    // SAFETY: all-zero bytes are a valid `msghdr`. `part`, `byte` and `room` outlive `recvmsg`,
    // which writes at most `msg_controllen` bytes into `room`. The header that `CMSG_FIRSTHDR`
    // returns lies inside `room`, and its data is read only for the length of one descriptor.
    let descriptor = unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &raw mut part;
        message.msg_iovlen = 1;
        message.msg_control = room.as_mut_ptr().cast();
        message.msg_controllen = size_of_val(&room) as _;
        if libc::recvmsg(socket.as_raw_fd(), &raw mut message, flags) != 1
            || message.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0
        {
            return None;
        }
        let header = libc::CMSG_FIRSTHDR(&raw const message);
        if header.is_null()
            || (*header).cmsg_level != libc::SOL_SOCKET
            || (*header).cmsg_type != libc::SCM_RIGHTS
            || (*header).cmsg_len != libc::CMSG_LEN(RawFd::BITS / 8) as _
        {
            return None;
        }
        libc::CMSG_DATA(header).cast::<RawFd>().read_unaligned()
    };
    // SAFETY: `recvmsg` installed `descriptor` in this process, and the result alone owns it.
    (descriptor >= 0).then(|| unsafe { OwnedFd::from_raw_fd(descriptor) })
}

/// When leader identity acquisition fails, `unstopped` preserves `error.kind()`. The message
/// identifies `call`, includes `error`, and says that the group of the leader `pid` was not
/// stopped. Where `error` is the code `lacking`, which `call` returns on a kernel older than the
/// stop needs, the message names Linux 5.4.
fn unstopped(pid: u32, call: &str, lacking: i32, error: &io::Error) -> io::Error {
    let floor = if error.raw_os_error() == Some(lacking) {
        "; the stop needs Linux 5.4 or later"
    } else {
        ""
    };
    let text = format!("the group of the leader {pid} was not stopped: {call}: {error}{floor}");
    io::Error::new(error.kind(), text)
}

/// How [`stop_group`] stops the process group a child leads.
#[derive(Clone, Copy)]
pub(crate) struct GroupStop<'a> {
    grace: Duration,
    ends_grace: Option<&'a dyn Fn() -> bool>,
    second_grace: bool,
    kills_leader: bool,
    reap: Option<Duration>,
    poll: Duration,
}

impl<'a> GroupStop<'a> {
    /// `new` is a stop whose grace after SIGTERM lasts `grace`, whose reap is bounded by `reap` (`None`
    /// permits an unbounded reap wait), and which pauses up to `poll` between two reads of the leader's
    /// state. Each grace ends once `ends` holds, as when a further signal is delivered; the stop calls
    /// `ends` at each pause of a grace. `ends` must preserve each child's wait status for its reaper.
    ///
    /// `new` accepts every `grace` and `reap`. [`stop_group`] checks both at its entry, ahead of its
    /// first signal, and returns `InvalidInput` for a `grace` or a `reap` that the monotonic clock
    /// cannot add to its reading, such as `Duration::MAX`; [`leader_left_within`] and [`polled`] take
    /// such a limit as no limit. [`stop_group`] runs its cleanup after that error, and the cleanup's
    /// wait under a `reap` the entry refused lasts until the leader ends.
    ///
    /// # Panics
    ///
    /// `poll` is zero, which would read the state with no pause.
    pub(crate) const fn new(
        grace: Duration,
        ends: Option<&'a dyn Fn() -> bool>,
        reap: Option<Duration>,
        poll: Duration,
    ) -> Self {
        assert!(!poll.is_zero(), "a stop pauses between two reads");
        Self {
            grace,
            ends_grace: ends,
            second_grace: false,
            kills_leader: false,
            reap,
            poll,
        }
    }

    /// `with_second_grace` sends SIGKILL after a grace the leader outlives and waits a second grace of the
    /// same length before the closing SIGKILL.
    #[must_use]
    pub(crate) const fn with_second_grace(mut self) -> Self {
        self.second_grace = true;
        self
    }

    /// `with_leader_kill` configures a stop with a bounded reap to signal a still-running leader with
    /// SIGKILL through its identity before the reap. The identity addresses the leader after it
    /// leaves the group.
    #[must_use]
    pub(crate) const fn with_leader_kill(mut self) -> Self {
        self.kills_leader = true;
        self
    }

    fn ends(&self) -> bool {
        self.ends_grace.is_some_and(|ends| ends())
    }

    /// The bound of the reap behind the closing SIGKILL, `None` for a reap with no bound.
    #[cfg(test)]
    pub(crate) const fn reap(&self) -> Option<Duration> {
        self.reap
    }

    #[cfg(test)]
    pub(crate) const fn kills_leader(&self) -> bool {
        self.kills_leader
    }
}

/// How [`stop_group`] left the child.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupStopped {
    /// The reap's status.
    Reaped(ExitStatus),
    /// The last poll of the reap found the leader running and the time check after it found the
    /// reap's bound reached; the leader stays unreaped. With no bound on the reap, the stop returns
    /// this only for a ptrace stop of a leader that this process traces, which is outside the
    /// stop's contract.
    Running,
    /// A wait outside this module reaped the leader, so the stop sent no signal after it saw that.
    ReapedElsewhere,
}

/// What [`signals`] leaves to do.
enum Signalled {
    /// The reap follows: the sequence sent its closing SIGKILL, or one of its signals found the group
    /// empty.
    Reap,
    /// A read of the leader's state found [`Leader::Reaped`], or the identity read [`Held::Gone`]
    /// directly ahead of a signal to the group.
    Gone,
}

/// `stop_group` stops the process group that `child`, held unreaped, leads, and then reaps it: SIGTERM to
/// the group; a grace for the leader's exit; when the leader still runs and the stop has a second grace,
/// SIGKILL to the group and the second grace; a closing SIGKILL to the group; and the reap within its
/// bound. Each grace starts once its signal is sent and ends at the leader's exit, at its bound or when the
/// stop's check holds. The stop refuses a grace or a reap bound that overflows the monotonic clock's
/// reading at its start, ahead of every signal. Each grace and a bounded reap measure their bound by
/// the time elapsed since their own start, so a bound admitted at the start holds until the stop
/// returns.
///
/// The stop's first act opens the leader's [`Identity`], a process descriptor on `child.id()`, and
/// the stop closes it when it returns. The descriptor names the process that stood at that id at
/// the open. That process is `child` where the caller kept the stop's contract up to the call: the
/// caller is `child`'s only waiter from its start until the stop returns, wait-any calls included,
/// and SIGCHLD has `SA_NOCLDWAIT` clear and either the default disposition or a handler. An exited
/// leader held unreaped meets that contract. Keeping the leader unreaped reserves its id, and so
/// its group's, throughout signaling.
///
/// The stop asks the identity for the leader's state, which leaves a status with its waiter:
/// behind each read of `/proc/<pid>/stat`, which goes by the id and gives the leader's parent,
/// process group and state letter. An answer of [`Held::Gone`] makes the leader
/// [`Leader::Reaped`] whatever the read gave, and an answer of running or ended lets the record
/// count, since the leader then held its id across the read. Where the state file is missing, as
/// in a procfs that hides the processes of another user, or holds a released task's record, the
/// answer is the state, and the stop signals the group that `child.id()` names. `stop_group` checks
/// that the child leads that group when it can read the leader's record. Where the read fails with
/// `EMFILE` or `ENFILE`, as when the stop's own descriptor took the last free one, the answer is
/// the state too, and `getpgid` on the id, directly behind that answer, checks that the child
/// leads the group. The stop then asks the identity a second time. [`Held::Gone`] there makes the
/// leader [`Leader::Reaped`] whatever `getpgid` gave, a failed question ends the stop with its own
/// error and no cleanup, and an answer of running or ended is the state where `getpgid` confirmed
/// the group. The stop also asks
/// directly ahead of each signal to the group, which `killpg` sends by the id: only a leader that
/// the identity reads as running or ended has its group signalled. It asks directly ahead of each
/// `child.try_wait()`, which reaps by the id and leaves the status in the handle: the stop calls it
/// only behind an answer of ended. With no bound on the reap, the wait for the leader's end is a
/// question to the identity with [`Asked::AtEnd`]. The leader's own SIGKILL goes through the
/// descriptor.
///
/// An answer of [`Held::Gone`] ends the signals, and the stop returns
/// [`GroupStopped::ReapedElsewhere`]. `ECHILD` from
/// `child.try_wait()` behind an answer of ended is also [`GroupStopped::ReapedElsewhere`], and so
/// is a `child.try_wait()` that finds a running child there: the id then names another child of
/// this process. If a signal finds the group empty, `stop_group` proceeds to the reap.
///
/// Each `killpg` or `child.try_wait()` call uses the id immediately after the identity check on
/// the same thread. The `/proc/<pid>/stat` read also uses the id, before its identity check. A
/// caller that keeps the contract is the only waiter, so the leader retains its id from each
/// identity check through the call that follows. With a second waiter that reaps the leader
/// between the identity check and `killpg`, the signal reaches another group only where the
/// leader's group is also empty and another process takes the id and makes a group of it before
/// the `killpg`. With such a reap between the identity check and `child.try_wait()`, the wait
/// takes another child's status only where that child of this process takes the id and ends before
/// the `try_wait`.
///
/// A wait that reaps `child` before the call violates the caller's contract before the stop opens
/// the identity. Where [`Identity::of`] then makes the empty identity, the stop sends zero signals
/// and makes zero waits through `child`. It returns [`GroupStopped::ReapedElsewhere`] under bounds
/// that [`admitted`] accepts and `InvalidInput` under a grace or a reap's bound that [`admitted`]
/// refuses, because the stop checks its bounds ahead of its first read of the leader. A caller
/// that reaped `child` through its
/// own handle gets those results while the id is vacant, with the status in its handle. Another
/// child of this process that holds the id at the open passes as the leader, and the stop's acts
/// reach that child. `killpg` targets the group named by the reused id: in the signal sequence,
/// and in the cleanup behind a readable record that names another group. The SIGKILL through the
/// descriptor targets that child whether or not the caller's handle holds a status. Behind an
/// answer of ended, `child.try_wait()` returns the status that the caller's handle holds and
/// leaves that other child unreaped; for a handle that holds no status, it reaps that other child
/// and takes its status.
///
/// [`stop_opened`] handles an open that fails with `EMFILE`, `ENFILE` or `ENOMEM`: the stop then
/// runs [`stop_by_id`]. If another waiter reaps the leader before or during the call, PID reuse
/// can redirect cleanup. The group SIGKILL targets the group named by the reused PID. If
/// `child.try_wait()` returns `Ok(None)`, `stop_by_id` attempts to kill the child at that PID.
/// After a successful child kill, an unbounded `child.wait()` can reap the replacement child.
///
/// A signal to the group succeeds where one member took it, the held leader included. A member other
/// than the leader that the caller lacks permission to signal keeps running while the group's signal
/// succeeds, and the stop returns the same result regardless of whether that member remains in the
/// group. A caller whose child can change its user id must arrange to stop members the caller lacks
/// permission to signal. A leader that this process traces is outside this contract: the identity
/// reads its ptrace stop as running, so a bounded reap returns [`GroupStopped::Running`] when the
/// time check after such a poll finds the bound reached, and a reap with no bound returns it when
/// the question with [`Asked::AtEnd`] reports such a stop.
///
/// With no bound on the reap, [`reap_signalled`] asks the identity once group signaling ends. It
/// reaps an ended leader through `child`, sends SIGKILL through the descriptor to a leader that
/// still runs, and enters the wait with no bound only if that signal returns success. This covers
/// the closing SIGKILL and a signal that found the group empty. `stop_group` targets the group
/// named by `child.id()`, and a signal finds that group empty only if every member has left it or
/// has been reaped. A readable record of a leader in another group fails the stop's read ahead of
/// the signal, and the cleanup follows that error. If the signal finds the group empty while the
/// identity reads the leader as running, procfs hides the record of a leader in another group, or
/// the leader left the group after the stop's last read of its record.
///
/// # Errors
///
/// `stop_group` returns immediately on each of these errors, with its cleanup skipped:
///
/// - [`Identity::of`] returns [`Unheld::Refused`]: the open fails with an error outside `ESRCH`,
///   `EINVAL`, `ENOENT`, `EMFILE`, `ENFILE`, and `ENOMEM`, such as `ENOSYS` or `EPERM`; the open
///   reports `ESRCH`, `EINVAL` or `ENOENT` while `waitid` by the id finds a child of this process
///   there or fails; or the first question to the descriptor
///   fails. A caller
///   that keeps the contract gets this error too. The stop has then sent zero signals and `child`
///   remains with its caller in its prior state. The error keeps the kind of the failed call, says
///   that the group was not stopped, and names the leader's id and, for `ENOSYS` from the open or
///   `EINVAL` from the question, Linux 5.4;
/// - a later question to the identity fails outside the cleanup; `stop_group` returns that error,
///   and the signals sent ahead of it stand;
/// - the leader's record names another parent, which reads as [`Leader::Reaped`], and the identity
///   then reads the leader as running or ended; `stop_group` returns an error of kind
///   `InvalidData`;
/// - with no bound on the reap, the SIGKILL that [`reap_signalled`] sends through the descriptor
///   after the group's signals returns `ESRCH` and the identity then reads the leader as running
///   or ended; `stop_group` returns the signal's `ESRCH`.
///
/// In the last two the record or the signal contradicts the identity about one process. Behind
/// each of the four errors the stop makes zero further reads, signals and waits, so `child` is as
/// the stop's acts ahead of the error left it. The third error shares its kind with a refused
/// record of the leader's state, which the cleanup follows.
///
/// Where the open fails with `EMFILE`, `ENFILE` or `ENOMEM`, `stop_group` runs [`stop_by_id`]
/// and returns an error that keeps the open's kind, names the leader's id and the open's error,
/// and says whether cleanup requested SIGKILL for the group by ID; for a grace or a reap's bound
/// that [`admitted`] refuses, `stop_group` returns `InvalidInput` behind the same acts.
///
/// `stop_group` runs cleanup on each remaining error: the grace or the reap's bound lies past the
/// range of the monotonic clock, which the stop checks ahead of its first signal; the check of the
/// procfs view fails other than with `EMFILE` or `ENFILE`, the read of the leader's record fails
/// other than with `ENOENT`, `ESRCH`, `EMFILE` or `ENFILE`, or [`parsed`] refuses the record,
/// while the
/// identity reads the leader as running or ended; `getpgid` behind such an `EMFILE` or `ENFILE`
/// fails or names another group while the identity's second answer reads the leader as running
/// or ended; a signal to the group fails other than at an
/// empty group; a `child.try_wait()` fails other than with `ECHILD`; or the SIGKILL through the
/// descriptor fails other than with `ESRCH`. The cleanup asks the identity first. An answer of
/// [`Held::Gone`] or a failed question ends the cleanup immediately, there and at each later
/// question of the cleanup, and the error returned stays the one that led to the cleanup. For a
/// leader that reads
/// running or ended, the cleanup requests SIGKILL for its group directly behind that answer and
/// before any wait that can reap it. It then asks again, reaps an ended leader through `child`,
/// and sends SIGKILL through the descriptor to a leader that still runs. If that signal succeeds,
/// the cleanup polls the identity for the leader's end up to the accepted reap bound, or asks with
/// [`Asked::AtEnd`] if the caller omitted the bound, and reaps the ended leader through `child`;
/// under a bound that `stop_group` rejected at entry the polls last until the leader ends. If that
/// signal returns `ESRCH`, the cleanup ends there. If the signal fails with another error, as for
/// a child that runs under another user id, the cleanup asks once more and reaps a leader that has
/// ended; a leader that still runs stays unreaped with its caller. `stop_group` returns the error
/// that led to the cleanup, whatever the cleanup's own calls return.
pub(crate) fn stop_group(child: &mut Child, stop: &GroupStop<'_>) -> io::Result<GroupStopped> {
    stop_opened(child, stop, &mut pidfd).map_err(io::Error::from)
}

/// `Unstopped` distinguishes an identity refusal ahead of every signal and reaping wait from a
/// failure that can follow either.
#[derive(Debug)]
pub(crate) enum Unstopped {
    /// [`Identity::of`] returned [`Unheld::Refused`]: the stop sent zero signals and made zero
    /// reaping waits, and `child` stays as its caller held it.
    Refused(io::Error),
    /// Every other error of [`stop_group`]: a signal or a reaping wait can precede it.
    Failed(io::Error),
}

impl From<Unstopped> for io::Error {
    fn from(unstopped: Unstopped) -> Self {
        match unstopped {
            Unstopped::Refused(error) | Unstopped::Failed(error) => error,
        }
    }
}

/// `stop_opened` is [`stop_group`] with `open` opening the process descriptor of the leader's
/// identity, for which [`stop_group`] passes [`pidfd`]. Behind [`Unheld::Scarce`] it asks [`held`]
/// once by the id and returns `InvalidInput` for a bound [`admitted`] refuses, else the error of
/// [`stop_by_id`], which runs in both cases.
pub(crate) fn stop_opened(
    child: &mut Child,
    stop: &GroupStop<'_>,
    open: &mut dyn FnMut(u32) -> io::Result<OwnedFd>,
) -> Result<GroupStopped, Unstopped> {
    let pid = child.id();
    let leader = match Identity::of(pid, open) {
        Ok(leader) => leader,
        Err(Unheld::Refused(error)) => return Err(Unstopped::Refused(error)),
        Err(Unheld::Scarce(error)) => {
            let bounds = admitted(stop.grace).and_then(|()| stop.reap.map_or(Ok(()), admitted));
            let (held, kill) = (held(pid), &mut Child::kill);
            let unheld = stop_by_id(child, stop, &error, held, &mut signal_group, kill);
            return Err(Unstopped::Failed(bounds.err().unwrap_or(unheld)));
        }
    };
    stop_with(
        child,
        stop,
        Path::new("/proc"),
        &mut signal_group,
        &mut |asked| leader.state(asked),
        &mut || leader.kill(),
    )
    .map_err(Unstopped::Failed)
}

#[cfg(test)]
thread_local! {
    /// `WAITS` counts this thread's calls to [`try_waited`] and to [`awaited`], in that order.
    static WAITS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// The stop polls by process ID through the caller's `Child` handle. Test builds count each call
/// before polling so each test can read its thread's wait count.
fn try_waited(child: &mut Child) -> io::Result<Option<ExitStatus>> {
    #[cfg(test)]
    WAITS.set((WAITS.get().0 + 1, WAITS.get().1));
    child.try_wait()
}

/// `stop_by_id` waits for the leader to exit through the caller's `Child` handle. Test builds
/// count each call before waiting, apart from the polls.
fn awaited(child: &mut Child) -> io::Result<ExitStatus> {
    #[cfg(test)]
    WAITS.set((WAITS.get().0, WAITS.get().1 + 1));
    child.wait()
}

/// `stop_by_id` is the stop behind [`Unheld::Scarce`], by the id and through `child`, and returns
/// the error [`unheld`] formats. If `held(pid)` returns [`Held::Gone`] or `Err(_)`, `stop_by_id`
/// returns before its first signal and wait. For [`Held::Running`] and [`Held::Ended`] it
/// requests SIGKILL for the group by the id and calls `child.try_wait()`. Only behind `Ok(None)`
/// does it call `kill(child)`, for which [`stop_opened`] passes `Child::kill`, and behind a kill
/// that succeeds it waits through `child` under the stop's bound, with `child.wait()` where the
/// stop has none. A handle that holds a status answers `try_wait` from it, which skips the kill
/// and the wait.
fn stop_by_id(
    child: &mut Child,
    stop: &GroupStop<'_>,
    error: &io::Error,
    held: io::Result<Held>,
    send: &mut dyn FnMut(libc::pid_t, i32) -> io::Result<bool>,
    kill: &mut dyn FnMut(&mut Child) -> io::Result<()>,
) -> io::Error {
    let withheld = match held {
        Ok(Held::Running | Held::Ended(_)) => None,
        Ok(Held::Gone) => Some(Cleaned::Gone),
        Err(_) => Some(Cleaned::Unread),
    };
    if let Some(cleaned) = withheld {
        return unheld(child.id(), cleaned, error);
    }
    let group = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
    let _ = send(group, libc::SIGKILL);
    if matches!(try_waited(child), Ok(None)) {
        match kill(child) {
            Ok(()) => drop(match stop.reap {
                Some(limit) => {
                    let polls = || try_waited(child);
                    polled_while(&within(limit), stop.poll, &|| false, polls).map(drop)
                }
                None => awaited(child).map(drop),
            }),
            Err(refused) if refused.raw_os_error() == Some(libc::ESRCH) => {}
            Err(_) => drop(try_waited(child)),
        }
    }
    unheld(child.id(), Cleaned::Requested, error)
}

/// [`unheld`] uses `Cleaned` to report whether [`stop_by_id`] requested SIGKILL.
enum Cleaned {
    /// The answer by the id was [`Held::Gone`], so [`stop_by_id`] sent zero signals.
    Gone,
    /// `held(pid)` returned an error, so [`stop_by_id`] took the error path before signaling.
    Unread,
    /// [`stop_by_id`] requested SIGKILL for the group and discarded the result.
    Requested,
}

/// `unheld` is the error of a stop whose identity `pidfd_open` refused for want of a descriptor or
/// of memory. It preserves `error.kind()`. The message names the leader `pid` and `error`, and says
/// what `cleaned` records of the cleanup by the id. The message distinguishes a confirmed
/// `Held::Gone` result from a failed `waitid` query.
fn unheld(pid: u32, cleaned: Cleaned, error: &io::Error) -> io::Error {
    let did = match cleaned {
        Cleaned::Requested => "so the stop requested SIGKILL for its group by its id",
        Cleaned::Gone => "and its id names no child of this process, so the stop sent no signal",
        Cleaned::Unread => "and waitid gave no answer for its id, so the stop sent no signal",
    };
    let text = format!(
        "the leader {pid} could not be held by a process descriptor, {did}: pidfd_open: {error}"
    );
    io::Error::new(error.kind(), text)
}

/// `Fault` determines whether [`stop_with`] runs its cleanup after an error.
enum Fault {
    /// The cleanup of [`stop_with`] follows the error.
    Cleanup(io::Error),
    /// The stop returns the error at once. A question to the identity failed, or the identity read
    /// the leader as running or ended behind a result that a reaped leader gives: a record that
    /// names another parent, or `ESRCH` from the SIGKILL that follows the group's signals.
    Unvouched(io::Error),
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Self {
        Self::Cleanup(error)
    }
}

/// A question to the leader's identity inside the stop. A failed question is
/// [`Fault::Unvouched`], so `?` on its result ends the stop with no cleanup.
type Ask<'a> = &'a mut dyn FnMut(Asked) -> Result<Held, Fault>;

/// `stop_with` is [`stop_group`] with `root` as the procfs that holds the leader's state, `send` sending
/// each signal to the group, `ask` asking the leader's identity for its state and `kill` sending
/// SIGKILL through that identity. [`stop_group`] passes [`Identity::state`] and [`Identity::kill`] of
/// the identity it opened on `child.id()`.
fn stop_with(
    child: &mut Child,
    stop: &GroupStop<'_>,
    root: &Path,
    send: &mut dyn FnMut(libc::pid_t, i32) -> io::Result<bool>,
    ask: &mut dyn FnMut(Asked) -> io::Result<Held>,
    kill: &mut dyn FnMut() -> io::Result<()>,
) -> io::Result<GroupStopped> {
    let pid = child.id();
    let group = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
    let ask: Ask<'_> = &mut |when| ask(when).map_err(Fault::Unvouched);
    let signalled = signals(root, pid, group, stop, send, ask);
    let ended = signalled.and_then(|signalled| match signalled {
        Signalled::Reap => reap_signalled(child, stop, ask, kill),
        Signalled::Gone => Ok(GroupStopped::ReapedElsewhere),
    });
    let error = match ended {
        Ok(stopped) => return Ok(stopped),
        Err(Fault::Unvouched(error)) => return Err(error),
        Err(Fault::Cleanup(error)) => error,
    };
    cleanup(child, stop, group, send, ask, kill);
    Err(error)
}

/// After `Fault::Cleanup` in [`stop_with`], `cleanup` attempts to
/// kill and reap the leader. It first calls `ask(Asked::Now)` and returns immediately where the
/// question fails or the answer is [`Held::Gone`]. For a leader that reads running or
/// ended, `cleanup` requests SIGKILL for `group`, then checks the leader through [`collected`],
/// which attempts to reap an ended leader, and calls `kill` for one that still runs. Behind a
/// `kill` that succeeds, `cleanup` calls [`reap`] and discards its result; after `ESRCH` it
/// finishes; after another error it calls [`collected`] once more.
fn cleanup(
    child: &mut Child,
    stop: &GroupStop<'_>,
    group: libc::pid_t,
    send: &mut dyn FnMut(libc::pid_t, i32) -> io::Result<bool>,
    ask: Ask<'_>,
    kill: &mut dyn FnMut() -> io::Result<()>,
) {
    match ask(Asked::Now) {
        Ok(Held::Running | Held::Ended(_)) => {}
        Ok(Held::Gone) | Err(_) => return,
    }
    let _ = send(group, libc::SIGKILL);
    if matches!(collected(child, Asked::Now, ask), Ok(GroupStopped::Running)) {
        match kill() {
            Ok(()) => drop(reap(child, stop, ask)),
            Err(refused) if refused.raw_os_error() == Some(libc::ESRCH) => {}
            Err(_) => drop(collected(child, Asked::Now, ask)),
        }
    }
}

/// `collected` asks the identity once and calls `child.try_wait()` only behind an answer of ended, so
/// the wait by the id can collect the leader's status if the leader remains unreaped. [`Held::Gone`] and
/// `ECHILD` from the wait are [`GroupStopped::ReapedElsewhere`]. A wait that finds a running child
/// behind an answer of ended is [`GroupStopped::ReapedElsewhere`] too: a wait elsewhere reaped the
/// ended leader and the id names another child of this process.
///
/// # Errors
///
/// [`Fault::Unvouched`] for a failed question; [`Fault::Cleanup`] when `child.try_wait()` fails
/// other than with `ECHILD`.
fn collected(child: &mut Child, when: Asked, ask: Ask<'_>) -> Result<GroupStopped, Fault> {
    Ok(match ask(when)? {
        Held::Gone => GroupStopped::ReapedElsewhere,
        Held::Running => GroupStopped::Running,
        Held::Ended(_) => match try_waited(child) {
            Ok(Some(status)) => GroupStopped::Reaped(status),
            Ok(None) => GroupStopped::ReapedElsewhere,
            Err(error) if error.raw_os_error() == Some(libc::ECHILD) => {
                GroupStopped::ReapedElsewhere
            }
            Err(error) => return Err(Fault::Cleanup(error)),
        },
    })
}

/// `leader_through` is the stop's read of its leader: [`record`] by the id, then one question to
/// the identity. [`Held::Gone`] is [`Leader::Reaped`] whatever the record's read gave, an error
/// included. Behind an answer of running or ended the leader held its id across the read, so the
/// record identifies the leader: `Leader::Reaped` yields `Fault::Unvouched`, any other recorded
/// state stands, and `Ok(None)` uses the identity's answer. Where the read failed with `EMFILE` or
/// `ENFILE`, which [`Unread::lacked_descriptor`] tells, as when the stop's own descriptor took the
/// last free one, `leader_through` calls `leads(pid)` and asks the identity again. [`Held::Gone`]
/// yields [`Leader::Reaped`] regardless of the `leads` result. Otherwise, a successful `leads`
/// check yields the state from the second answer, and a failed check yields `Fault::Cleanup`.
///
/// # Errors
///
/// [`Fault::Unvouched`] for a failed question, and for a record that names another parent while
/// the identity reads the leader as running or ended, with the kind `InvalidData`.
/// [`Fault::Cleanup`] for a [`record`] error when [`Unread::lacked_descriptor`] returns false, or
/// for any [`leads`] error, while the identity reads the leader as running or ended.
fn leader_through(root: &Path, pid: u32, ask: Ask<'_>) -> Result<Leader, Fault> {
    let read = record(root, pid, std::process::id());
    let held = match ask(Asked::Now)? {
        Held::Gone => return Ok(Leader::Reaped),
        held => held,
    };
    let unvouched = |found: &str| {
        let text = format!("the leader's state reads as reaped while {found}");
        Fault::Unvouched(io::Error::new(io::ErrorKind::InvalidData, text))
    };
    match (read, held) {
        (Ok(Some(Leader::Reaped)), Held::Ended(_)) => {
            Err(unvouched("the kernel holds an ended child at its id"))
        }
        (Ok(Some(Leader::Reaped)), _) => Err(unvouched("its wait finds the child running")),
        (Ok(Some(state)), _) => Ok(state),
        (Ok(None), held) => Ok(kept(held)),
        (Err(unread), _) if unread.lacked_descriptor() => {
            let led = leads(pid);
            match ask(Asked::Now)? {
                Held::Gone => Ok(Leader::Reaped),
                held => Ok(led.map(|()| kept(held))?),
            }
        }
        (Err(unread), _) => Err(Fault::Cleanup(unread.error)),
    }
}

/// `leads` asks `getpgid` for the process group of `pid` and returns `Ok` when that group's id is
/// `pid`. The call goes by the id, so its caller asks the leader's identity directly ahead of it.
///
/// # Errors
///
/// `leads` returns the OS error when `getpgid` fails and `InvalidData` when `getpgid` returns a
/// group ID other than `pid`.
fn leads(pid: u32) -> io::Result<()> {
    let id = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
    // SAFETY: `getpgid` takes one integer and touches no memory of the caller.
    let group = unsafe { libc::getpgid(id) };
    if group == id {
        return Ok(());
    }
    if group < 0 {
        return Err(io::Error::last_os_error());
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the child {pid} is in the process group {group}, so it leads no group of its own"),
    ))
}

/// `sent` asks the identity directly ahead of `send(group, signal)` and sends only for a leader that
/// reads running or ended, whose id then names its group. [`Signalled::Gone`] is [`Held::Gone`],
/// with zero calls of `send`; [`Signalled::Reap`] is a signal that found the group empty; `None` is
/// a signal the group took.
fn sent(
    group: libc::pid_t,
    signal: i32,
    send: &mut dyn FnMut(libc::pid_t, i32) -> io::Result<bool>,
    ask: Ask<'_>,
) -> Result<Option<Signalled>, Fault> {
    Ok(match ask(Asked::Now)? {
        Held::Gone => Some(Signalled::Gone),
        Held::Running | Held::Ended(_) => (!send(group, signal)?).then_some(Signalled::Reap),
    })
}

/// `signals` returns [`Signalled::Gone`] at the first read of the leader's state that finds
/// [`Leader::Reaped`] and at the first signal that [`sent`] withholds, which ends the group's signal
/// sequence.
fn signals(
    root: &Path,
    pid: u32,
    group: libc::pid_t,
    stop: &GroupStop<'_>,
    send: &mut dyn FnMut(libc::pid_t, i32) -> io::Result<bool>,
    ask: Ask<'_>,
) -> Result<Signalled, Fault> {
    admitted(stop.grace)?;
    stop.reap.map_or(Ok(()), admitted)?;
    if leader_through(root, pid, ask)? == Leader::Reaped {
        return Ok(Signalled::Gone);
    }
    if let Some(ended) = sent(group, libc::SIGTERM, send, ask)? {
        return Ok(ended);
    }
    let ends = || stop.ends();
    let left = |ask: Ask<'_>| {
        left_while(&within(stop.grace), stop.poll, &ends, || {
            leader_through(root, pid, ask)
        })
    };
    let mut state = left(ask)?;
    if state == Leader::Running && stop.second_grace {
        if let Some(ended) = sent(group, libc::SIGKILL, send, ask)? {
            return Ok(ended);
        }
        state = left(ask)?;
    }
    if state == Leader::Reaped {
        return Ok(Signalled::Gone);
    }
    Ok(sent(group, libc::SIGKILL, send, ask)?.unwrap_or(Signalled::Reap))
}

/// `reap_signalled` is [`reap`] for a stop whose reap is bounded and whose leader kill is unset.
/// With no bound, or with [`GroupStop::with_leader_kill`], it asks the identity
/// through [`collected`] first: [`Held::Ended`] triggers a reap attempt with `child.try_wait()`, and
/// [`Held::Gone`] is [`GroupStopped::ReapedElsewhere`]. For a leader that still runs it calls
/// `kill()`, for which [`stop_group`] passes [`Identity::kill`], and enters [`reap`] under the
/// stop's bound only if `kill` returns success. After `ESRCH` it asks the identity again. The kernel gives
/// `ESRCH` to a signal through a process descriptor only once the process is reaped, so
/// [`Held::Gone`] is [`GroupStopped::ReapedElsewhere`], and [`Held::Running`] and [`Held::Ended`],
/// which contradict the signal's answer, are [`Fault::Unvouched`].
/// If the initial [`collected`] call returns [`GroupStopped::Reaped`] or
/// [`GroupStopped::ReapedElsewhere`], or `ask` returns [`Held::Gone`] after `ESRCH`,
/// `reap_signalled` closes the child's piped stdin before returning.
///
/// # Errors
///
/// [`Fault::Unvouched`] when a question to the identity fails, or when `kill` returns `ESRCH` and
/// the identity then reports [`Held::Running`] or [`Held::Ended`]. In the latter case,
/// [`Fault::Unvouched`] preserves the `kill` error. [`Fault::Cleanup`] when `child.try_wait()`
/// fails other than with `ECHILD` or `kill` fails other than with `ESRCH`.
fn reap_signalled(
    child: &mut Child,
    stop: &GroupStop<'_>,
    ask: Ask<'_>,
    kill: &mut dyn FnMut() -> io::Result<()>,
) -> Result<GroupStopped, Fault> {
    if stop.reap.is_some() && !stop.kills_leader {
        return reap(child, stop, ask);
    }
    match collected(child, Asked::Now, ask)? {
        GroupStopped::Running => {}
        ended => {
            drop(child.stdin.take());
            return Ok(ended);
        }
    }
    match kill() {
        Ok(()) => reap(child, stop, ask),
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => match ask(Asked::Now)? {
            Held::Gone => {
                drop(child.stdin.take());
                Ok(GroupStopped::ReapedElsewhere)
            }
            Held::Running | Held::Ended(_) => Err(Fault::Unvouched(error)),
        },
        Err(error) => Err(Fault::Cleanup(error)),
    }
}

/// `admitted` is the entry check of [`stop_group`] for one bound, a grace or a reap's limit.
///
/// # Errors
///
/// `InvalidInput` when the monotonic clock cannot add `limit` to its reading at the call, as for
/// `Duration::MAX`. [`leader_left_within`] and [`polled`] take such a limit as no limit.
fn admitted(limit: Duration) -> io::Result<()> {
    Instant::now().checked_add(limit).map(drop).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "a stop's bound lies past the range of the monotonic clock",
        )
    })
}

/// With a bound, `reap` polls [`collected`] at pauses that grow up to `stop.poll`: each poll asks
/// the identity and calls `child.try_wait()` on [`Held::Ended`]. A status, a reap elsewhere or an
/// error ends the polling. [`GroupStopped::Running`] means that a poll found the leader running
/// and the subsequent check found that elapsed time since entry had reached the bound. A poll runs
/// ahead of each time check, so the last poll can reap a leader that ended past the bound. With
/// `None` it closes the child's piped stdin, as `Child::wait` does, and asks the identity with
/// [`Asked::AtEnd`], which lasts until the leader has an end or a ptrace stop to report. On
/// [`Held::Ended`], [`collected`] attempts to reap the leader with `child.try_wait()`. Each caller
/// enters that wait only after a SIGKILL through the identity returned success:
/// [`reap_signalled`] sends it ahead of the reap and [`stop_with`] in its cleanup. Elapsed time
/// stays below a bound that the stop's entry refused, so the cleanup's polls under such a bound
/// also last until the leader ends or a poll fails, after the same signal.
///
/// # Errors
///
/// As [`collected`].
fn reap(child: &mut Child, stop: &GroupStop<'_>, ask: Ask<'_>) -> Result<GroupStopped, Fault> {
    let Some(limit) = stop.reap else {
        drop(child.stdin.take());
        return collected(child, Asked::AtEnd, ask);
    };
    let left = polled_while(&within(limit), stop.poll, &|| false, || {
        let left = collected(child, Asked::Now, ask)?;
        Ok::<_, Fault>(Some(left).filter(|&left| left != GroupStopped::Running))
    })?;
    Ok(left.unwrap_or(GroupStopped::Running))
}

pub(crate) fn drain(
    stream: Option<impl Read + Send + 'static>,
) -> io::Result<JoinHandle<io::Result<Vec<u8>>>> {
    thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut stream) = stream {
            stream.read_to_end(&mut bytes)?;
        }
        Ok(bytes)
    })
}

pub(crate) fn joined(reader: JoinHandle<io::Result<Vec<u8>>>) -> io::Result<Vec<u8>> {
    reader.join().expect("a reader thread returns its bytes")
}

/// `capture` runs `command` with standard input inherited and returns its output once the child has
/// exited and both of its output pipes have closed. A signal recorded in `interrupt` before then kills a
/// child that still runs with SIGKILL, waits up to [`GRACE`] for it and returns the interruption, leaving
/// a pipe that a descendant holds to its reader.
/// The kill by process id is sound only while the caller holds the child unreaped and is its one
/// waiter: no other code of the process waits for any child, and SIGCHLD is neither ignored nor set
/// with `SA_NOCLDWAIT`.
///
/// # Errors
///
/// The outer error is a recorded signal; the inner one a start, a reader thread, a read or a wait that
/// fails. After a failed wait the child's state is unknown: no signal goes to it, no further wait
/// runs, and the reader threads are left unjoined.
pub(crate) fn capture(
    command: &mut Command,
    interrupt: &Interrupt,
) -> Result<io::Result<Output>, Interrupted> {
    let spawned = command
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    match spawned {
        Ok(child) => captured(child, interrupt),
        Err(error) => Ok(Err(error)),
    }
}

/// `captured` reads a started child's piped output streams and waits for it as [`capture`] does.
/// The kill by process id is sound only while the caller holds the child unreaped and is its one
/// waiter: no other code of the process waits for any child, and SIGCHLD is neither ignored nor set
/// with `SA_NOCLDWAIT`.
///
/// # Errors
///
/// The outer error is a recorded signal; the inner one a reader thread, a read or a wait that fails,
/// which leaves the child as [`capture`] states.
pub(crate) fn captured(
    mut child: Child,
    interrupt: &Interrupt,
) -> Result<io::Result<Output>, Interrupted> {
    let readers = drain(child.stdout.take()).and_then(|out| Ok((out, drain(child.stderr.take())?)));
    let (out, err) = match readers {
        Ok(readers) => readers,
        Err(error) => {
            let _ = child.kill();
            let _ = exited_within(&mut child, GRACE, None);
            return Ok(Err(error));
        }
    };
    let mut status = None;
    let mut pause = FIRST_PAUSE;
    loop {
        if status.is_none() {
            match child.try_wait() {
                Ok(exited) => status = exited,
                Err(error) => return Ok(Err(error)),
            }
        }
        if let Some(status) = status
            && out.is_finished()
            && err.is_finished()
        {
            let output = joined(out).and_then(|stdout| Ok((stdout, joined(err)?)));
            return Ok(output.map(|(stdout, stderr)| Output {
                status,
                stdout,
                stderr,
            }));
        }
        if let Err(stop) = interrupt.check() {
            if status.is_none() {
                let _ = child.kill();
                let _ = exited_within(&mut child, GRACE, None);
            }
            return Err(stop);
        }
        thread::sleep(pause);
        pause = (pause * 2).min(POLL);
    }
}

type Drained = (Vec<u8>, Option<Instant>);

/// A reaped child's output with the later of its two readers' samples.
type Ended = (Output, Option<Instant>);

type Slot = Arc<Mutex<Option<io::Result<Drained>>>>;

struct Readers {
    out: Slot,
    err: Slot,
    abandoned: Arc<AtomicBool>,
}

impl Readers {
    /// `of` starts one reader thread for the child's stdout and then one for its stderr. Each keeps
    /// at most `keep` bytes of its stream, as [`drained`] states.
    ///
    /// # Errors
    ///
    /// `of` returns the thread-start error. If the stderr thread fails to start, `of` also sets
    /// `abandoned` for the stdout reader.
    fn of(child: &mut Child, keep: usize) -> io::Result<Self> {
        let abandoned = Arc::new(AtomicBool::new(false));
        let started = abandonable(child.stdout.take(), &abandoned, keep)
            .and_then(|out| Ok((out, abandonable(child.stderr.take(), &abandoned, keep)?)));
        match started {
            Ok((out, err)) => Ok(Self {
                out,
                err,
                abandoned,
            }),
            Err(error) => {
                abandoned.store(true, Ordering::SeqCst);
                Err(error)
            }
        }
    }
}

/// `taken` moves a reader's result from `slot` into `held` when `held` is empty. If the lock is busy,
/// `taken` returns immediately and the caller retries on the next turn.
///
/// Invariant: while `held` is empty, an empty slot with a count of 1, both read under the slot's lock,
/// belongs to a reader that stores nothing. A reader stores its result under the lock and only then
/// drops its handle. So
/// `taken` finds any result the reader stored before `taken` acquired the lock, and a reader that has
/// yet to store still holds its handle and keeps the count at 2. An empty slot with a count of 1
/// therefore indicates a reader thread that unwound before storing a result. In that case, `taken`
/// sets `held` to `Some(Err(io::Error::other("a reader thread ended without a result")))`. A slot
/// built for an absent stream holds its result from the start. A reader that unwinds before its store
/// drops its handle without the slot's lock, so the last turn's look can still read a count of 2. On
/// that turn the capture can take the limit's path and return `None` in place of the ended-reader
/// error, unless a recorded signal or a failed stop takes precedence. An empty slot with a count of 1
/// also follows a result that a turn took into `held` and keeps; `taken` skips the slot check while
/// `held` is `Some`.
fn taken(held: &mut Option<io::Result<Drained>>, slot: &Slot) {
    if held.is_some() {
        return;
    }
    let mut stored = match slot.try_lock() {
        Ok(stored) => stored,
        Err(TryLockError::Poisoned(stored)) => stored.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    *held = stored.take().or_else(|| {
        (Arc::strong_count(slot) == 1)
            .then(|| Err(io::Error::other("a reader thread ended without a result")))
    });
}

/// `captured_within` reads the child's stdout and stderr on two threads and polls the child against a
/// deadline `limit` after entry on the monotonic clock. If that sum overflows, only a finished child
/// with both readers returned, a recorded signal or a failed poll ends the capture. Each reader stores
/// its bytes with a sample of `Instant::now()` taken once a read returns 0 bytes. The sample follows
/// the read and the store follows the sample, so a reader delayed between the read and the sample
/// counts an end that arrived just inside the deadline as late, and a reader delayed between the sample
/// and the store gives the limit where the last turn's look comes ahead of the store. A reader with no
/// sample is one whose stream the child was started without; it counts as inside the deadline. Each
/// turn caps its pause at [`POLL`] and at the time remaining, so the next turn may run after the
/// deadline. A turn reads the clock, looks at the readers, polls a child it has not yet reaped, looks
/// at the readers once more, and applies the first of these rules that holds:
///
/// 1. A failed poll of the child returns the poll's error at once and sets `abandoned` for both
///    readers. It sends the child no signal and waits for nothing, so the child stays unreaped, may
///    run on, and its exit status is unknown.
/// 2. A signal recorded in `interrupt` returns the outer `Err`.
/// 3. With both readers returned and the child reaped, the turn returns a reader's error if one
///    reader gave an error, whatever the samples and the clock read. Else it returns the output when
///    each reader's sample is at or before the deadline, and `None` when one is later. A turn after
///    the deadline can still return output if it observes the child's exit and both reader samples
///    meet the deadline; the look behind the poll makes that hold for a result stored while the turn
///    polled.
/// 4. A turn whose clock reading is at or after the deadline returns `None`.
///
/// Rules 2 and 4 send SIGKILL to a child that is still unreaped and wait without bound to reap it, and
/// they detach a reader whose stream a descendant holds. The kill by PID is sound only while the caller
/// retains exclusive reaping rights for `child`, and SIGCHLD uses the default disposition or a handler,
/// with `SA_NOCLDWAIT` clear.
///
/// A reader closes its stream after it stores its result, so a capture that returns the output can
/// return while a reader thread still holds its read end.
///
/// # Errors
///
/// The outer `Err` reports a recorded signal. The inner `Err` reports a failed start of a reader thread,
/// read, kill or wait, or a reader thread that ended without storing a result; a kill or wait failure
/// takes precedence over a recorded signal. If a reader thread cannot start, `captured_within` calls
/// `killed` and returns its error in preference to the start's. Once that kill and wait succeed,
/// a recorded signal returns the outer `Err` in preference to the start's error. On poll failure,
/// `captured_within` returns the poll error and leaves any recorded signal in `interrupt` for the
/// caller.
pub(crate) fn captured_within(
    mut child: Child,
    limit: Duration,
    interrupt: &Interrupt,
) -> Result<io::Result<Option<Output>>, Interrupted> {
    captured_from(&mut child, limit, interrupt)
}

/// `captured_from` is [`captured_within`] on a child its caller keeps, so the caller can end a child
/// that the capture left unreaped behind a failed poll.
pub(crate) fn captured_from(
    child: &mut Child,
    limit: Duration,
    interrupt: &Interrupt,
) -> Result<io::Result<Option<Output>>, Interrupted> {
    let kept = kept_from(child, limit, usize::MAX, interrupt)?;
    Ok(kept.map(|kept| kept.map(|(output, _)| output)))
}

/// `kept_within` is [`captured_within`] under each of its rules, with a bound on what it keeps and
/// with the time of the end it saw. Each reader keeps the first `keep` bytes of its stream and reads
/// what the child writes behind them to the stream's end without keeping it, as [`drained`] states:
/// the capture holds at most `keep` bytes of a stream beside its readers' chunks, and the child meets
/// no full pipe, so it runs to its end or to the deadline as under [`captured_within`]. The returned
/// output holds those first bytes of each stream, and each whole stream of at most `keep` bytes.
///
/// The instant beside the output is the time at which the capture saw the child's end: the latest of
/// the two readers' samples and of a reading of the same clock taken behind the poll that reaped the
/// child. A stream the child was started without has no sample. Each of the three follows what it
/// reads, so the instant is no earlier than the child's exit or than the end of a stream, and the
/// pauses of the capture's turns and the capture's return add nothing to it. A caller that judges a
/// deadline of its own by this instant reads no clock behind the capture's return.
///
/// # Errors
///
/// The errors of [`captured_within`].
pub(crate) fn kept_within(
    mut child: Child,
    limit: Duration,
    keep: usize,
    interrupt: &Interrupt,
) -> Result<io::Result<Option<(Output, Instant)>>, Interrupted> {
    kept_from(&mut child, limit, keep, interrupt)
}

/// `kept_from` is the capture of [`captured_within`], [`captured_from`] and [`kept_within`]: its
/// readers keep at most `keep` bytes of a stream, which is `usize::MAX` for a caller that names no
/// bound, and its output comes with the time of the end as [`kept_within`] states it.
fn kept_from(
    child: &mut Child,
    limit: Duration,
    keep: usize,
    interrupt: &Interrupt,
) -> Result<io::Result<Option<(Output, Instant)>>, Interrupted> {
    let entered = Instant::now();
    let cutoff = entered.checked_add(limit);
    let readers = match Readers::of(child, keep) {
        Ok(readers) => readers,
        Err(error) => {
            let unread = unread(child, error, interrupt, &mut killed)?;
            return Ok(unread.map(|never| match never {}));
        }
    };
    // `turns` returns an output only behind a poll that gave the child's status, so the entry's
    // reading reaches no caller.
    let mut reaped = entered;
    let mut poll = |child: &mut Child| {
        let exited = child.try_wait()?;
        if exited.is_some() {
            reaped = Instant::now();
        }
        Ok(exited)
    };
    let turned = turns(
        child,
        readers,
        cutoff,
        interrupt,
        &mut poll,
        &Instant::now,
        &thread::sleep,
    )?;
    Ok(turned.map(|ended| {
        ended.map(|(output, streams)| {
            (
                output,
                streams.map_or(reaped, |streams| streams.max(reaped)),
            )
        })
    }))
}

/// `unread` checks `interrupt` only after `end(child)` succeeds, so the check includes signals
/// recorded during cleanup. A failed `end` returns its own error, a recorded signal returns the
/// outer `Err`, and `start` is the inner error otherwise: `unread` returns no output.
fn unread(
    child: &mut Child,
    start: io::Error,
    interrupt: &Interrupt,
    end: &mut dyn FnMut(&mut Child) -> io::Result<()>,
) -> Result<io::Result<Infallible>, Interrupted> {
    match end(child) {
        Ok(()) => interrupt.check().map(|()| Err(start)),
        Err(cleanup) => Ok(Err(cleanup)),
    }
}

/// `poll` must reap `child` whenever it returns a status. `now`, `cutoff` and the readers' instants
/// must come from one clock. An output comes with the later of its two readers' samples, which is
/// `None` for a child started without both streams.
fn turns(
    child: &mut Child,
    readers: Readers,
    cutoff: Option<Instant>,
    interrupt: &Interrupt,
    poll: &mut dyn FnMut(&mut Child) -> io::Result<Option<ExitStatus>>,
    now: &dyn Fn() -> Instant,
    sleep: &dyn Fn(Duration),
) -> Result<io::Result<Option<Ended>>, Interrupted> {
    let Readers {
        out,
        err,
        abandoned,
    } = readers;
    let stopped = |child: &mut Child, reaped: bool| {
        abandoned.store(true, Ordering::SeqCst);
        if reaped { Ok(()) } else { killed(child) }
    };
    let (mut stdout, mut stderr) = (None, None);
    let mut status = None;
    let mut pause = FIRST_PAUSE;
    loop {
        let left = cutoff.map(|cutoff| cutoff.saturating_duration_since(now()));
        taken(&mut stdout, &out);
        taken(&mut stderr, &err);
        if status.is_none() {
            match poll(child) {
                Ok(exited) => status = exited,
                Err(error) => {
                    abandoned.store(true, Ordering::SeqCst);
                    return Ok(Err(error));
                }
            }
        }
        taken(&mut stdout, &out);
        taken(&mut stderr, &err);
        if let Err(stop) = interrupt.check() {
            return match stopped(child, status.is_some()) {
                Ok(()) => Err(stop),
                Err(error) => Ok(Err(error)),
            };
        }
        match (status, stdout.take(), stderr.take()) {
            (Some(status), Some(first), Some(second)) => {
                let drained = first.and_then(|stdout| Ok((stdout, second?)));
                return Ok(drained.map(|((stdout, first), (stderr, second))| {
                    let ended = first.max(second);
                    let late = ended
                        .zip(cutoff)
                        .is_some_and(|(ended, cutoff)| ended > cutoff);
                    let output = Output {
                        status,
                        stdout,
                        stderr,
                    };
                    (!late).then_some((output, ended))
                }));
            }
            (_, first, second) => (stdout, stderr) = (first, second),
        }
        if left == Some(Duration::ZERO) {
            return Ok(stopped(child, status.is_some()).map(|()| None));
        }
        let rest = cutoff.map_or(pause, |cutoff| {
            pause.min(cutoff.saturating_duration_since(now()))
        });
        if !rest.is_zero() {
            sleep(rest);
        }
        pause = (pause * 2).min(POLL);
    }
}

fn abandonable(
    stream: Option<impl Read + Send + 'static>,
    abandoned: &Arc<AtomicBool>,
    keep: usize,
) -> io::Result<Slot> {
    let Some(stream) = stream else {
        return Ok(Arc::new(Mutex::new(Some(Ok((Vec::new(), None))))));
    };
    let abandoned = Arc::clone(abandoned);
    let slot = Slot::default();
    let stored = Arc::clone(&slot);
    thread::Builder::new().spawn(move || {
        let mut stream = stream;
        let drained = drained(&mut stream, &abandoned, keep);
        // The reader stores its result under the slot's lock and drops `stored`, its handle of the
        // slot, when this closure ends, behind the store. `taken` rests on that order.
        *stored.lock().unwrap_or_else(PoisonError::into_inner) = Some(drained);
    })?;
    Ok(slot)
}

/// `drained` reads `stream` to its end and returns its first `keep` bytes with the clock's reading
/// behind the read that found the end. It reads what the stream holds behind those bytes in the same
/// chunk and keeps none of it, so the stream's writer meets no full pipe and the reader holds at most
/// `keep` bytes of the stream beside its chunk: the buffer of the kept bytes doubles as it fills and
/// is never asked to hold more than `keep`. A read that returns once `abandoned` holds ends the
/// reader with no bytes and no reading. The caller closes the stream after storing the result.
fn drained(stream: &mut impl Read, abandoned: &AtomicBool, keep: usize) -> io::Result<Drained> {
    let mut bytes = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        let count = match stream.read(&mut chunk) {
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if abandoned.load(Ordering::SeqCst) {
            return Ok((Vec::new(), None));
        }
        if count == 0 {
            return Ok((bytes, Some(Instant::now())));
        }
        let kept = count.min(keep - bytes.len());
        if bytes.capacity() - bytes.len() < kept {
            let doubled = bytes.capacity().saturating_mul(2).min(keep);
            bytes.reserve_exact(doubled.max(bytes.len() + kept) - bytes.len());
        }
        bytes.extend_from_slice(&chunk[..kept]);
    }
}

/// `killed` sends SIGKILL to the unreaped `child` and waits for it with no bound; until that wait reaps
/// it, its process id names this child alone.
fn killed(child: &mut Child) -> io::Result<()> {
    child.kill()?;
    child.wait().map(drop)
}

#[cfg(test)]
#[path = "process_tests.rs"]
pub(crate) mod tests;
