//! Signals and child processes that the tools share: the record of the handled signals and its
//! handlers, the hold and the block of those signals, the refusal of a run with SIGCHLD ignored, the
//! reading of a child's exit, the wait for a child that sees a recorded signal, the captured child, and
//! the stop of a process group that a child leads.
//!
//! The handlers of SIGINT, SIGTERM and SIGHUP record the first of them in [`INTERRUPT`] and count each
//! delivery; a later signal leaves the first one as it is.
//! The tools `weaken-orderings`, `plant-runner`, `mutants-diff`, `model-links`, `chaos-receipt-replay`
//! and `suite-with-selection` install these handlers, and `red-green` installs handlers of its own that
//! record into the same value. Each of the seven reads the record between its own steps through
//! [`Interrupt::check`] or [`Interrupt::recorded`]. While a child runs, the following waits check the
//! record: [`capture`] in `weaken-orderings`, `mutants-diff` and `red-green`; [`captured`] in
//! `weaken-orderings` and `plant-runner`; [`exited_within`] in `plant-runner`; [`captured_within`] in
//! `chaos-receipt-replay`; the check that `mutants-diff` passes to [`leader_left_within`] and that the
//! library module `test_run` passes to [`leader_left_by`]; and a poll of its own in `weaken-orderings`,
//! `suite-with-selection` and `red-green`. Only interrupt-aware waits check the record; [`exited_by`]
//! passes a predicate that always returns `false`. A signal recorded during startup remains available
//! when a wait checks for interruption. A wait can return a completed result before that check. An
//! interrupt-aware wait polls the child and checks the record between pauses that start at 0.5 ms and
//! double up to a cap, 20 ms unless the caller names another, on the monotonic clock.
//!
//! A group's stop reads its leader's state from `/proc/<pid>/stat` and reaps the leader only after its
//! last signal, so while the stop signals the group the leader's id names that group alone. That holds
//! while the caller is the leader's only waiter from its start until the stop returns: no other code of
//! the process waits for that child or for any child, and SIGCHLD is neither ignored nor set with
//! `SA_NOCLDWAIT`. Where the state file is missing, as in a procfs that hides the
//! processes of another user, the stop reads the leader's state from the kernel through [`held`]. A
//! leader that reads as [`Leader::Reaped`], `ECHILD` and [`GroupStopped::ReapedElsewhere`] report a
//! reap outside the stop. A child that the kernel holds at the leader's id after the leader read as
//! [`Leader::Reaped`], or after `ESRCH` from the SIGKILL that follows the group's signals, ends the
//! stop with its error at once: the id may then name another child of this process.
//!
//! A start that registers [`exec_last`]'s hook last reports the kernel's refusal of a file as its
//! error: that hook calls `execve` on each candidate path of the program. The standard library's own
//! start after a hook calls `execvp`, which in glibc runs a file the kernel refuses with `ENOEXEC`
//! by `/bin/sh`; each of the crate's starts that registers a hook of its own calls [`exec_last`]
//! directly ahead of the start.

use std::collections::BTreeMap;
use std::ffi::{CString, OsStr};
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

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
/// `PATH`: the value `confstr` returns for `_CS_PATH`, which glibc's `execvp` searches.
///
/// # Errors
///
/// `default_path` returns an error if the second `confstr` call returns zero or a length greater
/// than the first call reported.
fn default_path() -> io::Result<Vec<u8>> {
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

/// `candidates` lists the paths a search for `program` tries, in order: `program` itself where it
/// is empty or holds a `/`; otherwise each entry of `path`, or of [`default_path`] where the child
/// has no `PATH`, joined with `program` by [`crate::paths::join`]: a `/` stands between them, the
/// entry's own where it ends in one. For a nonempty `program` without a `/`, these are the paths
/// glibc 2.34's `execvp` tries, except behind an entry shorter than `PATH_MAX` bytes that ends in
/// a `/`, where glibc adds a second `/`. Python's `subprocess` reuses the trailing `/` for a bare
/// program name. The candidate is then one byte shorter against the kernel's bound on a path's
/// length, and it is the filename `execve` receives, which the interpreter of a `#!` script gets
/// as the script's path. An empty
/// entry gives `program` alone, which the kernel reads against the child's working directory as
/// it reads every relative candidate. An entry of `PATH_MAX` bytes or more gives `program` alone
/// where another entry follows it, and ends the list where it is the last. The list includes
/// paths regardless of whether they exist.
///
/// # Errors
///
/// `candidates` returns `ENAMETOOLONG` ahead of the fork for a searched `program` of more than
/// `NAME_MAX` bytes, so a joined candidate is at most `entry.len() + 1 + NAME_MAX` bytes long.
/// Glibc tries each entry for such a name and returns the kernel's error, which is `ENOENT`
/// where every entry's directory is missing. `candidates` returns `InvalidInput` if a generated candidate contains a NUL byte and propagates errors
/// from [`default_path`].
fn candidates(program: &OsStr, path: Option<&OsStr>) -> io::Result<Vec<CString>> {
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
        let long = entry.len() >= libc::PATH_MAX as usize;
        if long && entries.peek().is_none() {
            break;
        }
        let joined = if long {
            name.to_vec()
        } else {
            crate::paths::join(entry, name)
        };
        found.push(c_text(&joined)?);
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
    fn of(command: &Command, environment: Environment) -> io::Result<Self> {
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
            candidates: candidates(command.get_program(), path.as_deref())?,
            argv: array(&texts[..arguments]),
            envp: changed.then(|| array(&texts[arguments..])),
            _texts: texts,
        })
    }

    /// `exec` tries the candidates in order and returns the error the search ends on. An error
    /// other than `ENOENT`, `ENOTDIR`, `EACCES`, `ESTALE`, `ENODEV` and `ETIMEDOUT` ends the
    /// search at its candidate. After the last candidate the error is `EACCES` where a candidate
    /// gave it, and the last candidate's error otherwise. A call of `execve` that succeeds
    /// replaces the process, so `exec` returns after failed calls alone.
    fn exec(&self) -> io::Error {
        let envp = match &self.envp {
            Some(envp) => envp.as_ptr(),
            None => inherited(),
        };
        let mut denied = false;
        let mut last = io::Error::from_raw_os_error(libc::ENOENT);
        for candidate in &self.candidates {
            // SAFETY: `execve` is async-signal-safe. `candidate` is a NUL-terminated text, and
            // `argv` and `envp` are null-terminated arrays of pointers to NUL-terminated texts:
            // the image built them before the fork and this child only reads them, or `envp` is
            // the block the child inherited. A call that returns has failed and left the child
            // as it was.
            unsafe { libc::execve(candidate.as_ptr(), self.argv.as_ptr(), envp) };
            last = io::Error::last_os_error();
            match last.raw_os_error() {
                Some(libc::EACCES) => denied = true,
                Some(
                    libc::ENOENT | libc::ENOTDIR | libc::ESTALE | libc::ENODEV | libc::ETIMEDOUT,
                ) => {}
                _ => return last,
            }
        }
        if denied {
            io::Error::from_raw_os_error(libc::EACCES)
        } else {
            last
        }
    }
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
/// hooks return `Ok(())`, and this hook returns an error or replaces the process. On a musl
/// target, whose `execvp` starts no shell, `exec_last` checks `command` against `environment`
/// and its `arg0`, returns `Ok(())` and leaves `command` as it is: the start is the standard
/// library's own, with musl's search. On every other C library `exec_last` registers the hook,
/// and the search the hook makes there is the one measured on glibc.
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
/// The search follows glibc 2.34's `execvp`, except in the join behind an entry that ends in a
/// `/`, and uses the child's `PATH`. A program that is empty or holds a `/` is the one
/// candidate. For any other program, the parent appends the program name to each entry shorter
/// than `PATH_MAX` bytes of the child's `PATH`, or of the value glibc's `confstr` gives for
/// `_CS_PATH` where the child has none, and inserts a `/` between them only for an entry that
/// lacks a trailing `/`, as Python's `subprocess` joins an entry and a bare program name, where
/// glibc's `execvp` appends one more `/` even when the entry already ends in `/`; an empty entry
/// names the working directory. An entry of
/// `PATH_MAX` bytes or more contributes the program name alone when another entry follows it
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
/// value, `ENAMETOOLONG` for a searched program of more than `NAME_MAX` bytes, and the errors of
/// [`shown`] and [`default_path`]. The first two and the error of [`shown`] come back on every
/// C library. Each of these errors leaves the hook list unchanged. A NUL
/// byte in the program or in an argument reaches `exec_last` replaced by the standard library,
/// which refuses the command at its start; for a command that holds such an argument and a
/// searched program of more than `NAME_MAX` bytes, `exec_last` returns `ENAMETOOLONG` first.
pub(crate) fn exec_last(command: &mut Command, environment: Environment) -> io::Result<()> {
    agreed(command, environment)?;
    if cfg!(target_env = "musl") {
        return Ok(());
    }
    let image = Image::of(command, environment)?;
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
/// or from the kernel through [`held`] where that file is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Leader {
    /// A state other than `Z`, or `Z` while another thread of the process still runs. A child that this
    /// process traces and that stops reads so too, whatever stops it.
    Running,
    /// The state `Z` with one thread left: the process exited and is held unreaped, so its id still names
    /// its group.
    Exited,
    /// The state file is missing or holds a released task's record and the kernel holds no such child
    /// of this process, or the record names another parent: a wait outside this module reaped the
    /// leader.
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

fn at(path: &Path, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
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
    let path = root.join("self/status");
    let status = fs::read(&path).map_err(|error| at(&path, &error))?;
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
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "{} holds no NStgid line of the one id {own}, so /proc shows another PID namespace",
            path.display()
        ),
    ))
}

/// What the kernel holds of a child of this process, as [`held`] reads it.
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
/// `pid` must be the id of a child the caller holds unreaped. Once a wait has reaped that child the
/// kernel can give its id to another process: `held` then reads [`Held::Gone`], or the state of
/// another child of this process that took the id.
///
/// # Errors
///
/// `waitid` fails with an error other than `ECHILD` or `EINTR`.
pub(crate) fn held(pid: u32) -> io::Result<Held> {
    loop {
        // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a pointer to a
        // local that outlives the call; `si_status` reads the field `waitid` set for a child, or the
        // zero it left.
        let (found, signal, code, status) = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            let found = libc::waitid(libc::P_PID, pid, &mut info, options);
            (found, info.si_signo, info.si_code, info.si_status())
        };
        if found == 0 {
            return Ok(reported(signal, code, status));
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ECHILD) => return Ok(Held::Gone),
            Some(libc::EINTR) => {}
            _ => return Err(error),
        }
    }
}

/// `reported` reads the `si_signo`, `si_code` and `si_status` that a `waitid` with `WNOHANG` left for a
/// child. A zero `si_signo` is a child with nothing to report. `CLD_EXITED` carries the exit code, and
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
fn leader_under(root: &Path, pid: u32, own: u32) -> io::Result<Leader> {
    own_view(root, own)?;
    let path = root.join(pid.to_string()).join("stat");
    let hidden =
        |error: &io::Error| matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH));
    match fs::read(&path) {
        Ok(stat) if !released_task(&stat) => parsed(&stat, pid, own).map_err(|reason| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} {reason}", path.display()),
            )
        }),
        Err(error) if !hidden(&error) => Err(at(&path, &error)),
        _ => Ok(match held(pid)? {
            Held::Gone => Leader::Reaped,
            Held::Running => Leader::Running,
            Held::Ended(_) => Leader::Exited,
        }),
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
fn polled<T>(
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

/// `polled_while` is [`polled`] with `left` giving the time left to the limit, `None` for no limit.
fn polled_while<T>(
    left: &dyn Fn() -> Option<Duration>,
    cap: Duration,
    ended: &dyn Fn() -> bool,
    mut step: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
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
    left_under(Path::new("/proc"), pid, &until(cutoff), cap, ended)
}

/// `left_under` is [`leader_left_by`] with `root` as the procfs and `left` giving the time left to the
/// limit, `None` for no limit.
fn left_under(
    root: &Path,
    pid: u32,
    left: &dyn Fn() -> Option<Duration>,
    cap: Duration,
    ended: &dyn Fn() -> bool,
) -> io::Result<Leader> {
    let own = std::process::id();
    let left = polled_while(left, cap, ended, || {
        Ok(Some(leader_under(root, pid, own)?).filter(|&state| state != Leader::Running))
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

/// How [`stop_group`] stops the process group a child leads.
#[derive(Clone, Copy)]
pub(crate) struct GroupStop<'a> {
    grace: Duration,
    ends_grace: Option<&'a dyn Fn() -> bool>,
    second_grace: bool,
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

    fn ends(&self) -> bool {
        self.ends_grace.is_some_and(|ends| ends())
    }
}

/// How [`stop_group`] left the child.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupStopped {
    /// The reap's status.
    Reaped(ExitStatus),
    /// The last poll of the reap found the leader running and the time check after it found the
    /// reap's bound reached; the leader stays unreaped.
    Running,
    /// A wait outside this module reaped the leader, so the stop sent no signal after it saw that.
    ReapedElsewhere,
}

/// What [`signals`] leaves to do.
enum Signalled {
    /// The reap follows: the sequence sent its closing SIGKILL, or one of its signals found the group
    /// empty.
    Reap,
    /// A read of the leader's state found [`Leader::Reaped`]: the kernel holds no such child of this
    /// process, or the leader's record names another parent.
    Gone,
}

/// `stop_group` stops the process group that `child`, held unreaped, leads, and then reaps it: SIGTERM to
/// the group; a grace for the leader's exit; when the leader still runs and the stop has a second grace,
/// SIGKILL to the group and the second grace; a closing SIGKILL to the group; and the reap within its
/// bound. Each grace starts once its signal is sent and ends at the leader's exit, at its bound or when the
/// stop's check holds. The stop refuses a grace or a reap bound that overflows the monotonic clock's
/// reading at its start, ahead of every signal. Each grace and a bounded reap measure their bound by
/// the time elapsed since their own start, so a bound admitted at the start holds until the stop
/// returns. Keeping the leader unreaped reserves its id, and so its group's, throughout
/// signaling, which holds only while the caller is `child`'s only waiter from its start until the stop
/// returns: no other code of the process waits for `child` or for any child, and SIGCHLD is neither
/// ignored nor set with `SA_NOCLDWAIT`. An exited leader held unreaped meets that. If a signal finds the
/// group empty, `stop_group` proceeds to the reap. The stop detects a wait elsewhere only after that wait
/// has reaped the leader. A leader that reads as [`Leader::Reaped`] stops the signals, and the stop
/// asks the kernel through [`held`], which leaves a status with its waiter. When [`held`] reports
/// [`Held::Gone`], `stop_group` returns [`GroupStopped::ReapedElsewhere`] immediately; a caller that
/// reaped `child` through its own handle ahead of the stop gets that result too, with the status in
/// its handle. `ECHILD` from the reap is also [`GroupStopped::ReapedElsewhere`]. When the kernel still
/// holds the leader but procfs hides its
/// state file, `stop_group` signals the group that `child.id()` names. `stop_group` checks that the
/// child leads that group when it can read the leader's record. A state file whose read is denied
/// causes `stop_group` to return the read error.
///
/// A signal to the group succeeds where one member took it, the held leader included. A member other
/// than the leader that the caller lacks permission to signal keeps running while the group's signal
/// succeeds, and the stop returns the same result regardless of whether that member remains in the
/// group. A caller whose child can change its user id must arrange to stop members the caller lacks
/// permission to signal. A leader that this process traces is outside this contract: a wait returns
/// its ptrace stop as a status.
///
/// With no bound on the reap, [`reap_signalled`] sends SIGKILL to the id of a leader that
/// `child.try_wait()` finds running after group signaling ends, and enters the unbounded wait only if
/// that signal returns success. This covers the closing SIGKILL and a signal that found the group
/// empty. `stop_group` targets the group named by `child.id()`, and a signal finds that group empty
/// only if every member has left it or has been reaped. A readable record of a leader in another
/// group fails the stop's read ahead of the signal, and the cleanup follows that error. If the signal
/// finds the group empty, one of the following occurred: procfs hides the record of a leader in
/// another group; the leader left the group after the stop's last read of its record; or a wait
/// outside the stop reaped the leader after the stop's last read of its state. The id alone does not
/// tell the three apart. After an outside reap, the reap's waits by the id report `ECHILD`, which is
/// [`GroupStopped::ReapedElsewhere`], unless another child of this process took the id first. A
/// bounded reap's polls can then take that child's status. With an unbounded reap, the initial
/// `child.try_wait()` can take that child's exit status; if it finds the child running,
/// `reap_signalled` sends SIGKILL to the id and waits for the child if that signal succeeds. A
/// caller that is `child`'s only waiter keeps the leader unreaped, so another child of this process
/// cannot take the leader's id before the reap.
///
/// # Errors
///
/// `stop_group` returns immediately on either of these errors:
///
/// - the leader reads as [`Leader::Reaped`] and [`held`] then finds a child at its id, running or
///   ended; `stop_group` returns an error of kind `InvalidData`;
/// - with no bound on the reap, the SIGKILL that [`reap_signalled`] sends to the leader's own id
///   after the group's signals returns `ESRCH` and [`held`] then finds a child at that id, running
///   or ended; `stop_group` returns the signal's `ESRCH`.
///
/// A reaped leader gives `ECHILD` to a wait, and the kernel gives `ESRCH` to a signal only for a
/// vacant PID. A child found after either result may therefore be another child of this process
/// that took the leader's id. After the [`Leader::Reaped`] read it may also be `child` itself, when
/// that read was wrong. `stop_group` skips its cleanup for these two errors: the cleanup's read of
/// the state, its SIGKILL to the group and to the id, and its wait could reach that other child. A
/// caller that gets one of the two errors must neither signal nor wait through `child`: either act
/// may reach another child of this process. The first error shares its kind with a failed read of
/// the leader's state, which the cleanup follows, so a caller that does not tell the two apart
/// treats `child` this way after every error of the stop.
///
/// `stop_group` runs cleanup on each remaining error: the grace or the reap's bound lies past the
/// range of the monotonic clock, which the stop checks ahead of its first signal; a read of the
/// leader's state fails; a signal to the group fails other than at an empty group; a
/// `child.try_wait()` fails other than with `ECHILD`; the SIGKILL that follows the group's signals
/// fails other than with `ESRCH`; the read through [`held`] after a [`Leader::Reaped`] read or after
/// that `ESRCH` fails; or the reap fails. The cleanup reads the leader's state. A leader that reads as
/// [`Leader::Reaped`] ends the
/// cleanup immediately. For a leader that reads running or exited, or whose read fails, the cleanup
/// requests SIGKILL for its group before any wait that can reap it, since the sole-waiter
/// precondition holds it unreaped. It then calls `child.try_wait()` and sends SIGKILL to the id of a
/// child that this call finds running. If that signal succeeds, cleanup polls for the child's end up
/// to the accepted reap bound, or waits until the child ends if the caller omitted the bound or
/// `stop_group` rejected it at entry. If that signal returns `ESRCH`, the cleanup ends there: the id
/// is then vacant or names a process the stop does not hold. If the signal fails with another error,
/// as for a child that runs under another user id, the cleanup calls `child.try_wait()` once: that
/// call reaps a child that has exited, and a child that still runs stays unreaped with its caller.
/// When the caller broke the sole-waiter precondition and the cleanup's read fails or finds another
/// child of this process at the id, each of these acts can reach a process that took the id: the
/// group's SIGKILL reaches the group the id then names, `child.try_wait()` takes the status of an
/// exited child, and the cleanup targets a running child at that id with SIGKILL and, on success,
/// polls or waits for that child. `stop_group` returns the error that led to the cleanup, whatever
/// the cleanup's own calls return.
pub(crate) fn stop_group(child: &mut Child, stop: &GroupStop<'_>) -> io::Result<GroupStopped> {
    stop_with(
        child,
        stop,
        Path::new("/proc"),
        &mut signal_group,
        &mut Child::kill,
        &mut leader_under,
    )
}

/// `Fault` determines whether [`stop_with`] runs its cleanup after an error.
enum Fault {
    /// The cleanup of [`stop_with`] follows the error.
    Cleanup(io::Error),
    /// The kernel holds a child at the leader's id after a result that a reaped leader gives: a
    /// [`Leader::Reaped`] read, or `ESRCH` from the SIGKILL that follows the group's signals. The
    /// leader's id may name another child of this process, and the stop returns the error at once.
    Unvouched(io::Error),
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Self {
        Self::Cleanup(error)
    }
}

/// `stop_with` is [`stop_group`] with `root` as the procfs that holds the leader's state, `send` sending
/// each signal to the group, `kill` sending SIGKILL to the leader itself and `reread` reading the
/// leader's state for the cleanup after a [`Fault::Cleanup`].
fn stop_with(
    child: &mut Child,
    stop: &GroupStop<'_>,
    root: &Path,
    send: &mut dyn FnMut(libc::pid_t, i32) -> io::Result<bool>,
    kill: &mut dyn FnMut(&mut Child) -> io::Result<()>,
    reread: &mut dyn FnMut(&Path, u32, u32) -> io::Result<Leader>,
) -> io::Result<GroupStopped> {
    let (pid, own) = (child.id(), std::process::id());
    let group = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
    let unvouched = |found: &str| {
        let text = format!("the leader's state reads as reaped while {found}");
        Fault::Unvouched(io::Error::new(io::ErrorKind::InvalidData, text))
    };
    let signalled = signals(root, pid, group, stop, send).map_err(Fault::Cleanup);
    let ended = signalled.and_then(|signalled| match signalled {
        Signalled::Reap => reap_signalled(child, stop, kill),
        Signalled::Gone => match held(pid)? {
            Held::Gone => Ok(GroupStopped::ReapedElsewhere),
            Held::Running => Err(unvouched("its wait finds the child running")),
            Held::Ended(_) => Err(unvouched("the kernel holds an ended child at its id")),
        },
    });
    let error = match ended {
        Ok(stopped) => return Ok(stopped),
        Err(Fault::Unvouched(error)) => return Err(error),
        Err(Fault::Cleanup(error)) => error,
    };
    if matches!(reread(root, pid, own), Ok(Leader::Reaped)) {
        return Err(error);
    }
    let _ = send(group, libc::SIGKILL);
    if matches!(child.try_wait(), Ok(None)) {
        match kill(child) {
            Ok(()) => drop(reap(child, stop)),
            Err(refused) if refused.raw_os_error() == Some(libc::ESRCH) => {}
            Err(_) => drop(child.try_wait()),
        }
    }
    Err(error)
}

/// `signals` returns [`Signalled::Gone`] at the first read of the leader's state that finds
/// [`Leader::Reaped`], which ends the group's signal sequence.
fn signals(
    root: &Path,
    pid: u32,
    group: libc::pid_t,
    stop: &GroupStop<'_>,
    send: &mut dyn FnMut(libc::pid_t, i32) -> io::Result<bool>,
) -> io::Result<Signalled> {
    admitted(stop.grace)?;
    stop.reap.map_or(Ok(()), admitted)?;
    if leader_under(root, pid, std::process::id())? == Leader::Reaped {
        return Ok(Signalled::Gone);
    }
    if !send(group, libc::SIGTERM)? {
        return Ok(Signalled::Reap);
    }
    let ends = || stop.ends();
    let left = || left_under(root, pid, &within(stop.grace), stop.poll, &ends);
    let mut state = left()?;
    if state == Leader::Running && stop.second_grace {
        if !send(group, libc::SIGKILL)? {
            return Ok(Signalled::Reap);
        }
        state = left()?;
    }
    if state == Leader::Reaped {
        return Ok(Signalled::Gone);
    }
    send(group, libc::SIGKILL)?;
    Ok(Signalled::Reap)
}

/// `reap_signalled` is [`reap`] for a stop whose reap is bounded. With no bound it calls
/// `child.try_wait()` first: an end is the result, and `ECHILD` is [`GroupStopped::ReapedElsewhere`].
/// For a leader that still runs it calls `kill(child)`, for which [`stop_group`] passes `Child::kill`,
/// and enters the unbounded wait only if `kill` returns success. After `ESRCH` it asks the kernel
/// through [`held`], which leaves a status with its waiter. The kernel gives `ESRCH` to a signal only
/// for a vacant PID. An unreaped child retains its PID after exit, so a child that [`held`] then
/// finds at the id, running or ended, took the id after the leader's reap: [`Held::Gone`] is
/// [`GroupStopped::ReapedElsewhere`], and [`Held::Running`] and [`Held::Ended`] are
/// [`Fault::Unvouched`].
/// If the unbounded path's initial `child.try_wait()` yields an exit status or `ECHILD`, or its
/// post-`ESRCH` call to [`held`] yields [`Held::Gone`], `reap_signalled` closes the child's piped
/// stdin before returning `Reaped(status)` for an exit status or `ReapedElsewhere` for `ECHILD` or
/// [`Held::Gone`].
///
/// # Errors
///
/// [`Fault::Unvouched`] when `kill` returns `ESRCH` and [`held`] then finds a child at the id,
/// carrying that `ESRCH`. [`Fault::Cleanup`] when `child.try_wait()` fails other than with `ECHILD`,
/// `kill` fails other than with `ESRCH`, [`held`] fails, or [`reap`] fails.
fn reap_signalled(
    child: &mut Child,
    stop: &GroupStop<'_>,
    kill: &mut dyn FnMut(&mut Child) -> io::Result<()>,
) -> Result<GroupStopped, Fault> {
    if stop.reap.is_some() {
        return Ok(reap(child, stop)?);
    }
    match reaped(child.try_wait())? {
        GroupStopped::Running => {}
        ended => {
            drop(child.stdin.take());
            return Ok(ended);
        }
    }
    match kill(child) {
        Ok(()) => Ok(reap(child, stop)?),
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => match held(child.id())? {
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

/// With a bound, `reap` polls `child.try_wait()` at pauses that grow up to `stop.poll`. A status or an
/// error ends the polling: `reap` wraps a status in [`GroupStopped::Reaped`] and propagates an error
/// other than `ECHILD`. [`GroupStopped::Running`] means that a poll found the child running and the
/// time check after it found the bound reached by the time elapsed since the call. A poll runs ahead
/// of each time check, so the last poll can reap a child that ended past the bound. With `None` it
/// calls `child.wait()`, which lasts until the child ends. Each caller enters that wait only after a
/// SIGKILL to the leader's own id returned success: [`reap_signalled`] sends it ahead of the reap and
/// [`stop_with`] in its cleanup. Elapsed time stays below a bound that the stop's entry refused, so
/// the cleanup's polls under such a bound also last until the child ends or a poll fails, after the
/// same signal. `ECHILD` from either wait is [`GroupStopped::ReapedElsewhere`].
///
/// # Errors
///
/// A wait fails other than with `ECHILD`.
fn reap(child: &mut Child, stop: &GroupStop<'_>) -> io::Result<GroupStopped> {
    reaped(match stop.reap {
        Some(limit) => polled_while(&within(limit), stop.poll, &|| false, || child.try_wait()),
        None => child.wait().map(Some),
    })
}

fn reaped(waited: io::Result<Option<ExitStatus>>) -> io::Result<GroupStopped> {
    match waited {
        Ok(status) => Ok(status.map_or(GroupStopped::Running, GroupStopped::Reaped)),
        Err(error) if error.raw_os_error() == Some(libc::ECHILD) => {
            Ok(GroupStopped::ReapedElsewhere)
        }
        Err(error) => Err(error),
    }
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

type Slot = Arc<Mutex<Option<io::Result<Drained>>>>;

struct Readers {
    out: Slot,
    err: Slot,
    abandoned: Arc<AtomicBool>,
}

impl Readers {
    /// `of` starts one reader thread for the child's stdout and then one for its stderr.
    ///
    /// # Errors
    ///
    /// `of` returns the thread-start error. If the stderr thread fails to start, `of` also sets
    /// `abandoned` for the stdout reader.
    fn of(child: &mut Child) -> io::Result<Self> {
        let abandoned = Arc::new(AtomicBool::new(false));
        let started = abandonable(child.stdout.take(), &abandoned)
            .and_then(|out| Ok((out, abandonable(child.stderr.take(), &abandoned)?)));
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
/// `killed` and returns its error in preference to the start's. On poll failure, `captured_within`
/// returns the poll error and leaves any recorded signal in `interrupt` for the caller.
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
    let cutoff = Instant::now().checked_add(limit);
    let readers = match Readers::of(child) {
        Ok(readers) => readers,
        Err(error) => return Ok(killed(child).and(Err(error))),
    };
    let mut poll = |child: &mut Child| child.try_wait();
    turns(
        child,
        readers,
        cutoff,
        interrupt,
        &mut poll,
        &Instant::now,
        &thread::sleep,
    )
}

/// `poll` must reap `child` whenever it returns a status. `now`, `cutoff` and the readers' instants
/// must come from one clock.
fn turns(
    child: &mut Child,
    readers: Readers,
    cutoff: Option<Instant>,
    interrupt: &Interrupt,
    poll: &mut dyn FnMut(&mut Child) -> io::Result<Option<ExitStatus>>,
    now: &dyn Fn() -> Instant,
    sleep: &dyn Fn(Duration),
) -> Result<io::Result<Option<Output>>, Interrupted> {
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
                    let late = first
                        .max(second)
                        .zip(cutoff)
                        .is_some_and(|(ended, cutoff)| ended > cutoff);
                    (!late).then_some(Output {
                        status,
                        stdout,
                        stderr,
                    })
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
) -> io::Result<Slot> {
    let Some(stream) = stream else {
        return Ok(Arc::new(Mutex::new(Some(Ok((Vec::new(), None))))));
    };
    let abandoned = Arc::clone(abandoned);
    let slot = Slot::default();
    let stored = Arc::clone(&slot);
    thread::Builder::new().spawn(move || {
        let mut stream = stream;
        let drained = drained(&mut stream, &abandoned);
        // The reader stores its result under the slot's lock and drops `stored`, its handle of the
        // slot, when this closure ends, behind the store. `taken` rests on that order.
        *stored.lock().unwrap_or_else(PoisonError::into_inner) = Some(drained);
    })?;
    Ok(slot)
}

/// `drained` reads `stream` to its end and returns its bytes with the clock's reading behind the read
/// that found the end. A read that returns once `abandoned` holds ends the reader with no bytes and no
/// reading. The caller closes the stream after storing the result.
fn drained(stream: &mut impl Read, abandoned: &AtomicBool) -> io::Result<Drained> {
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
        bytes.extend_from_slice(&chunk[..count]);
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
