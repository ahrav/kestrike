//! A run stops early at its deadline or at the first of SIGTERM, SIGINT and SIGHUP. Either sends
//! SIGTERM to the campaign command that runs, and [`STOP_WAIT`] later SIGKILL to the command's
//! process group and to the command, if the command still runs. A command that ends at the SIGTERM
//! ends the stop. The run counts and kills surviving group members through its cgroups.
//!
//! The deadline bounds the campaign commands together: its clock starts at the first command. The
//! deadline and the stop wait run on [`Instant`], the monotonic clock, which stands still while the
//! host is suspended. The stopper holds each command unreaped while it signals it, so the command's
//! PID identifies the command and the group it leads. Under an ignored SIGCHLD the kernel reaps
//! each command at its end; the stopper then reads the command's exit as 0, as the script does.

use std::ffi::{CString, OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use crate::environ::{self, Environ};
use crate::json::{Integer, Text};
use crate::process::{self, Interrupt};
use crate::text::text;

use super::files::{RunError, at, create_new};
use super::sweep::Fault;

/// The time from the SIGTERM of a stopped campaign command to its SIGKILL.
pub const STOP_WAIT: Duration = Duration::from_secs(120);
/// The script's `POLL_S`, which the run record names. [`Stopper::run`] looks at a running command at
/// pauses of at most [`process::POLL`].
pub const POLL: Duration = Duration::from_millis(500);

/// The number of the last stop signal a handler of [`record_last`] received, 0 before the first.
static LAST: AtomicI32 = AtomicI32::new(0);

/// `record_last` adds to each of SIGINT, SIGTERM and SIGHUP that has a handler an action that
/// stores the signal's number in [`LAST`]. A run calls it once, behind
/// `process::install_handlers`, from its only thread.
///
/// # Errors
///
/// Reading a disposition or adding an action fails.
pub(super) fn record_last() -> io::Result<()> {
    for signal in process::SIGNALS {
        // SAFETY: zero is a valid value of `current`, and the query writes the disposition into it.
        let handler = unsafe {
            let mut current: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(signal, std::ptr::null(), &mut current) != 0 {
                return Err(io::Error::last_os_error());
            }
            current.sa_sigaction
        };
        if handler == libc::SIG_IGN || handler == libc::SIG_DFL {
            continue;
        }
        // SAFETY: the action stores one integer in an atomic of a static, which takes no lock and
        // allocates nothing, so the action is async-signal-safe.
        unsafe { signal_hook::low_level::register(signal, move || store_last(signal)) }?;
    }
    Ok(())
}

fn store_last(signal: i32) {
    LAST.store(signal, Ordering::SeqCst);
}

/// The search path of a program named without a `/` whose environment holds no `PATH`, the
/// interpreter's `os.defpath`.
const DEFPATH: &[u8] = b"/bin:/usr/bin";

/// What a child of [`started`] passes to `execve`: the candidate paths in the order of the search,
/// the argument array and the environment array. Each array ends with a null pointer, and each of
/// its other pointers leads into the buffer of a `CString` that `_texts` owns.
struct Image {
    candidates: Vec<CString>,
    argv: Vec<*const libc::c_char>,
    envp: Vec<*const libc::c_char>,
    _texts: Vec<CString>,
}

// SAFETY: each non-null pointer of `argv` and `envp` points into the heap buffer of a `CString`
// that `_texts` owns. A buffer keeps its address when the value moves and is freed only with the
// value, and `Image::of` is the last code to write a buffer or an array.
unsafe impl Send for Image {}
// SAFETY: `Image::of` leaves the arrays and their buffers immutable, so threads may read them
// together.
unsafe impl Sync for Image {}

/// `candidates` lists the paths the script's `subprocess` tries for `program`: `program` itself
/// where it holds a `/`; otherwise each entry of the `PATH` of `environ`, or of [`DEFPATH`] where
/// `environ` holds none, joined with `program`. An empty entry gives `program` alone, which the
/// kernel resolves against the child's working directory. A trailing `/` of an entry serves as
/// the separator.
pub(super) fn candidates(program: &OsStr, environ: &Environ) -> io::Result<Vec<CString>> {
    let name = program.as_bytes();
    if name.contains(&b'/') {
        return Ok(vec![CString::new(name)?]);
    }
    let path = environ::get(environ, "PATH").map_or(DEFPATH, |path| path.as_bytes());
    let joined = |entry: &[u8]| {
        let mut candidate = entry.to_vec();
        if !entry.is_empty() && !entry.ends_with(b"/") {
            candidate.push(b'/');
        }
        candidate.extend_from_slice(name);
        CString::new(candidate).map_err(io::Error::from)
    };
    path.split(|&byte| byte == b':').map(joined).collect()
}

impl Image {
    /// The returned `Image` holds the program and the arguments of `command` and the variables of
    /// `environ`, the first of each name, in their order.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a NUL byte in the program, an argument, a candidate or a variable.
    fn of(command: &Command, environ: &Environ) -> io::Result<Self> {
        let mut texts = vec![CString::new(command.get_program().as_bytes())?];
        for argument in command.get_args() {
            texts.push(CString::new(argument.as_bytes())?);
        }
        let arguments = texts.len();
        for (name, value) in environ::first_of_each(environ.clone()) {
            let entry = [name.as_bytes(), b"=", value.as_bytes()].concat();
            texts.push(CString::new(entry)?);
        }
        let array = |texts: &[CString]| -> Vec<*const libc::c_char> {
            let pointers = texts.iter().map(|text| text.as_ptr());
            pointers.chain([std::ptr::null()]).collect()
        };
        Ok(Self {
            candidates: candidates(command.get_program(), environ)?,
            argv: array(&texts[..arguments]),
            envp: array(&texts[arguments..]),
            _texts: texts,
        })
    }

    /// `exec` calls `execve` on successive candidates in order. If all calls fail, `exec` returns
    /// the first error that is neither `ENOENT` nor `ENOTDIR`, or the last candidate's error where
    /// each is one of the two. A call of `execve` that succeeds replaces the process. `exec`
    /// uses the image's preallocated storage and lock-free operations.
    fn exec(&self) -> io::Error {
        let (mut kept, mut last) = (0, libc::ENOENT);
        for candidate in &self.candidates {
            // SAFETY: `execve` is async-signal-safe. `candidate` is a NUL-terminated text, and
            // `argv` and `envp` are null-terminated arrays of pointers to NUL-terminated texts
            // the image built before the fork, which this child only reads.
            unsafe { libc::execve(candidate.as_ptr(), self.argv.as_ptr(), self.envp.as_ptr()) };
            last = io::Error::last_os_error().raw_os_error().unwrap_or(last);
            if kept == 0 && last != libc::ENOENT && last != libc::ENOTDIR {
                kept = last;
            }
        }
        io::Error::from_raw_os_error(if kept == 0 { last } else { kept })
    }
}

/// `keep_three` attempts to set `FD_CLOEXEC` on the open descriptors above 2. A descriptor can
/// survive `execve` if the enumeration or `fcntl` fails. `keep_three` enumerates `/proc/self/fd`
/// through `getdents64`. If `open` fails, `keep_three` attempts `F_SETFD` on each descriptor
/// number in `3..most`. `keep_three` uses stack storage and async-signal-safe calls, so a
/// `pre_exec` hook may call it.
fn keep_three(most: libc::c_int) {
    /// The byte offsets of `d_reclen` and `d_name` in a `linux_dirent64`.
    const RECLEN: usize = 16;
    const NAME: usize = 19;
    let mark = |descriptor: libc::c_int| {
        // SAFETY: `fcntl` with `F_SETFD` takes three integers and reads no memory of the caller.
        // The flag is a `c_ulong`, the operand musl's `fcntl` reads.
        unsafe { libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC as libc::c_ulong) };
    };
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
    // SAFETY: the path is a NUL-terminated literal, and `open` reads no other memory.
    let listing = unsafe { libc::open(c"/proc/self/fd".as_ptr(), flags) };
    if listing < 0 {
        (3..most).for_each(mark);
        return;
    }
    let mut entries = [0_u8; 4096];
    loop {
        // SAFETY: `entries` is writable for its length, the length passed, and outlives the call.
        // The call passes six words, the count musl's `syscall` reads.
        let read = unsafe {
            libc::syscall(
                libc::SYS_getdents64,
                libc::c_long::from(listing),
                entries.as_mut_ptr() as libc::c_long,
                entries.len() as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
            )
        };
        let Some(read) = usize::try_from(read).ok().filter(|&read| read > 0) else {
            break;
        };
        let mut at = 0;
        while let Some(length) = entries.get(at + RECLEN..at + RECLEN + 2) {
            let length = usize::from(u16::from_ne_bytes([length[0], length[1]]));
            if at >= read || length <= NAME {
                break;
            }
            let name = entries.get(at + NAME..at + length).unwrap_or_default();
            let digits = name.iter().take_while(|&&byte| byte != 0);
            let number = digits.clone().try_fold(0, |number: libc::c_int, &byte| {
                let digit = byte.checked_sub(b'0').filter(|&digit| digit < 10)?;
                number.checked_mul(10)?.checked_add(digit.into())
            });
            match number {
                Some(number) if digits.count() > 0 && number > 2 && number != listing => {
                    mark(number);
                }
                _ => {}
            }
            at += length;
        }
    }
    // SAFETY: `listing` is the descriptor this function opened, and nothing else holds it.
    unsafe { libc::close(listing) };
}

/// `started` starts `command` with the variables of `environ` alone, as the script's `subprocess`
/// starts a child: SIGPIPE and SIGXFSZ at their default action, the descriptors above 2 that
/// [`keep_three`] marks closed at the `execve`, and the program found by the search of
/// [`candidates`]. With `session` the child leads a session of its own and starts with each
/// caught stop signal at its default action. The child starts with the signal mask of the thread
/// that calls `started`. The caller sets
/// the program, the arguments, the working directory and the standard streams of `command`.
///
/// # Errors
///
/// `InvalidInput` for a NUL byte in the program, an argument or a variable, with no child
/// started. `started` propagates spawn and child-setup errors. If the executable search fails, it
/// returns the first search error that is neither `ENOENT` nor `ENOTDIR`, or the last candidate's.
pub(super) fn started(mut command: Command, environ: &Environ, session: bool) -> io::Result<Child> {
    let image = Image::of(&command, environ)?;
    // SAFETY: `sysconf` takes one integer and reads no memory of the caller.
    let most = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    let most = libc::c_int::try_from(most).unwrap_or(libc::c_int::MAX);
    let most = if most < 0 { 256 } else { most };
    // SAFETY: all-zero bytes are a valid `sigset_t`; with a null new set, `pthread_sigmask` only
    // writes the calling thread's mask into `inherited`, which outlives the call.
    let inherited = unsafe {
        let mut inherited: libc::sigset_t = std::mem::zeroed();
        match libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &mut inherited) {
            0 => inherited,
            status => return Err(io::Error::from_raw_os_error(status)),
        }
    };
    // SAFETY: the hook runs in the forked child before `exec`. It calls `signal`, `setsid`,
    // `sigaction`, `sigprocmask`, `keep_three` and `Image::exec`, each
    // async-signal-safe by its
    // contract. `keep_three` uses a stack buffer in the child. `Image::exec` reads `errno` after
    // each failed `execve` and selects the search error. The closure owns the image and the
    // signal set. Zero is a valid `sigaction`, which the query overwrites. The hook is the
    // command's last, and it replaces the process or returns its
    // error.
    unsafe {
        command.pre_exec(move || {
            for signal in [libc::SIGPIPE, libc::SIGXFSZ] {
                if libc::signal(signal, libc::SIG_DFL) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
            }
            if session {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                for signal in process::SIGNALS {
                    let mut current: libc::sigaction = std::mem::zeroed();
                    if libc::sigaction(signal, std::ptr::null(), &mut current) != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    let caught = current.sa_sigaction != libc::SIG_IGN
                        && current.sa_sigaction != libc::SIG_DFL;
                    if caught && libc::signal(signal, libc::SIG_DFL) == libc::SIG_ERR {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            if libc::sigprocmask(libc::SIG_SETMASK, &inherited, std::ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
            keep_three(most);
            Err(image.exec())
        });
    }
    command.spawn()
}

/// `Stopper` stops the campaign commands of one run at the run's deadline and at a stop signal
/// recorded in `interrupt`. It starts no command once the run has stopped, and it holds each command
/// unreaped while it signals it.
pub struct Stopper<'a> {
    interrupt: &'a Interrupt,
    deadline_s: Integer,
    stop_wait: Duration,
    deadline: Option<Instant>,
    kill_at: Option<Instant>,
    deadline_fired: bool,
}

fn sent(result: libc::c_int) -> io::Result<()> {
    match result {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn id_of(child: &Child) -> io::Result<libc::pid_t> {
    libc::pid_t::try_from(child.id()).map_err(io::Error::other)
}

/// `reaped_elsewhere` holds for the error of a wait that found no child: the kernel reaped the
/// child at its end, as it does under an ignored SIGCHLD, or another waiter did.
pub(super) fn reaped_elsewhere(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::ECHILD)
}

/// While a `Blocked` stands, the calling thread blocks SIGINT, SIGTERM and SIGHUP outside
/// [`Blocked::pause`]. A pending stop signal interrupts the pause if the previous mask permits
/// delivery and a handler runs.
struct Blocked {
    previous: libc::sigset_t,
}

impl Blocked {
    fn new() -> io::Result<Self> {
        let handled = process::handled_set();
        // SAFETY: all-zero bytes are a valid `sigset_t`, which `pthread_sigmask` overwrites with
        // the mask it held; `handled` is an initialized set, and both outlive the call.
        let (status, previous) = unsafe {
            let mut previous: libc::sigset_t = std::mem::zeroed();
            let status = libc::pthread_sigmask(libc::SIG_BLOCK, &handled, &mut previous);
            (status, previous)
        };
        match status {
            0 => Ok(Self { previous }),
            status => Err(io::Error::from_raw_os_error(status)),
        }
    }

    /// `pause` sleeps for `pause` under the mask the thread held before this `Blocked`, and
    /// returns early when a signal's handler has run.
    ///
    /// # Errors
    ///
    /// `pause` returns `Ok(())` on `EINTR` and propagates other `ppoll` errors.
    fn pause(&self, pause: Duration) -> io::Result<()> {
        // SAFETY: all-zero bytes are a valid `timespec`, padding included.
        let mut time: libc::timespec = unsafe { std::mem::zeroed() };
        time.tv_sec = libc::time_t::try_from(pause.as_secs()).unwrap_or(libc::time_t::MAX);
        time.tv_nsec = i32::try_from(pause.subsec_nanos())
            .unwrap_or(i32::MAX)
            .into();
        // SAFETY: `ppoll` with no descriptors reads `time` and `previous`, an initialized set,
        // which both outlive the call.
        if unsafe { libc::ppoll(std::ptr::null_mut(), 0, &time, &self.previous) } >= 0 {
            return Ok(());
        }
        match io::Error::last_os_error() {
            error if error.kind() == io::ErrorKind::Interrupted => Ok(()),
            error => Err(error),
        }
    }
}

impl Drop for Blocked {
    fn drop(&mut self) {
        let _ = process::mask(libc::SIG_SETMASK, &self.previous);
    }
}

impl<'a> Stopper<'a> {
    pub fn new(interrupt: &'a Interrupt, deadline_s: &Integer) -> Self {
        Self::within(interrupt, deadline_s, STOP_WAIT)
    }

    pub(super) fn within(
        interrupt: &'a Interrupt,
        deadline_s: &Integer,
        stop_wait: Duration,
    ) -> Self {
        Self {
            interrupt,
            deadline_s: deadline_s.clone(),
            stop_wait,
            deadline: None,
            kill_at: None,
            deadline_fired: false,
        }
    }

    pub fn signal(&self) -> Option<i32> {
        let last = LAST.load(Ordering::SeqCst);
        let recorded = self.interrupt.recorded()?;
        Some(if last == 0 { recorded } else { last })
    }

    pub fn deadline_fired(&self) -> bool {
        self.deadline_fired
    }

    pub fn stopped(&self) -> bool {
        self.signal().is_some() || self.deadline_fired
    }

    /// `late` returns whether the deadline has fired. The first call that finds the deadline passed
    /// fires it, unless a stop signal already stands: a run a signal stopped keeps the signal as
    /// its one cause.
    pub fn late(&mut self) -> bool {
        let passed = self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline);
        if !self.stopped() && passed {
            self.deadline_fired = true;
        }
        self.deadline_fired
    }

    pub fn reason(&self) -> Option<String> {
        if let Some(signal) = self.signal() {
            return Some(format!("run_scenario: stopped by signal {signal}"));
        }
        let seconds = &self.deadline_s;
        let passed = format!("run_scenario: the run passed its deadline of {seconds} s");
        self.deadline_fired.then_some(passed)
    }

    /// While `kill_at` is `None`, `terminate` tries to schedule SIGKILL for `stop_wait` from now.
    /// Clock overflow leaves `kill_at` unset. Each call attempts SIGTERM and treats `ESRCH` as
    /// success.
    fn terminate(&mut self, child: &Child) -> io::Result<()> {
        if self.kill_at.is_none() {
            self.kill_at = Instant::now().checked_add(self.stop_wait);
        }
        // SAFETY: `kill` takes two integers and reads no memory of the caller.
        match sent(unsafe { libc::kill(id_of(child)?, libc::SIGTERM) }) {
            Err(error) if error.raw_os_error() != Some(libc::ESRCH) => Err(error),
            _ => Ok(()),
        }
    }

    /// `kill` sends SIGKILL to the group `child` leads and to `child`, and returns the error of the
    /// signal to `child`.
    fn kill(child: &mut Child) -> io::Result<()> {
        // SAFETY: `killpg` takes two integers and reads no memory of the caller.
        let _ = id_of(child).and_then(|id| sent(unsafe { libc::killpg(id, libc::SIGKILL) }));
        child.kill()
    }

    /// `run` runs one campaign command to its end in a session of its own, with standard input on
    /// the null device and its output in the new files `out` and `err`, and returns its exit,
    /// negative for a signal. `argv` holds the program and its arguments, and `<word>` in an error
    /// is `argv[1]` when present and empty otherwise. `run` returns `None` if it observes a stop
    /// before spawning the command.
    ///
    /// The caller must be the sole waiter of the command. When a wait finds no child, as under
    /// an ignored SIGCHLD or a SIGCHLD action with `SA_NOCLDWAIT`, `run` returns the exit 0.
    ///
    /// # Errors
    ///
    /// `run` returns `cannot start <word>: <error>` for a capture file it cannot create and a
    /// start that fails, the error naming the file or the program. An empty
    /// `argv` is a system fault, and a deadline too large for a float is the fault `OverflowError`.
    /// When `followed` returns an error, `run` attempts SIGKILL on the group and on `child`, calls
    /// `child.wait()` and returns the error as a system fault.
    pub fn run(
        &mut self,
        argv: &[OsString],
        environ: &Environ,
        cwd: &Path,
        out: &Path,
        err: &Path,
    ) -> Result<Option<i32>, Fault> {
        self.late();
        if self.stopped() {
            return Ok(None);
        }
        let word = argv
            .get(1)
            .map_or_else(Text::new, |word| Text::from_os(word));
        let unstarted =
            |fault: Fault| RunError::new(text!("cannot start ", word, ": ", fault.words()));
        let Some((program, arguments)) = argv.split_first() else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
        };
        if self.deadline.is_none() {
            let shown = self.deadline_s.to_string();
            if shown.parse::<f64>().is_ok_and(f64::is_infinite) {
                let words = Text::from("int too large to convert to float");
                return Err(Fault::Shape("OverflowError", words));
            }
            let limit = match shown.parse() {
                Ok(seconds) => Some(Duration::from_secs(seconds)),
                Err(_) if self.deadline_s < Integer::from(0_u64) => Some(Duration::ZERO),
                Err(_) => None,
            };
            self.deadline = limit.and_then(|limit| Instant::now().checked_add(limit));
        }
        let stdout = at(create_log(out), out).map_err(unstarted)?;
        let stderr = at(create_log(err), err).map_err(unstarted)?;
        self.late();
        if self.stopped() {
            return Ok(None);
        }
        let mut command = Command::new(program);
        command.args(arguments).current_dir(cwd);
        command.stdin(Stdio::null()).stdout(stdout).stderr(stderr);
        let spawned = environ::check(environ).and_then(|()| started(command, environ, true));
        let mut child = at(spawned, Path::new(program)).map_err(unstarted)?;
        let exit = match self.followed(&mut child) {
            Ok(exit) => exit,
            Err(error) => {
                let _ = Self::kill(&mut child);
                let _ = child.wait();
                return Err(Fault::Os(error));
            }
        };
        self.late();
        Ok(Some(exit))
    }

    /// `followed` polls `child` until its exit, at pauses of at most [`process::POLL`] that a
    /// stop signal's delivery ends, and returns the exit, negative for a signal and 0 where the
    /// wait finds no child. A positive initial `interrupt.deliveries()` count queues one SIGTERM.
    /// Each poll that finds `child` running attempts any queued SIGTERM plus one per delivery
    /// counted since the previous sample. `followed` also attempts SIGTERM when it
    /// detects the deadline before escalation begins. On each poll that finds `child` still
    /// running and `kill_at` at or before the sampled time, `followed` attempts SIGKILL.
    fn followed(&mut self, child: &mut Child) -> io::Result<i32> {
        let blocked = Blocked::new()?;
        let mut seen = self.interrupt.deliveries();
        let mut owed = usize::from(seen > 0);
        let mut pause = process::FIRST_PAUSE;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok(crate::python::returncode(status)),
                Ok(None) => {}
                Err(error) if reaped_elsewhere(&error) => return Ok(0),
                Err(error) => return Err(error),
            }
            let now = Instant::now();
            let deliveries = self.interrupt.deliveries();
            owed = owed.saturating_add(deliveries.saturating_sub(seen));
            seen = deliveries;
            for _ in 0..std::mem::take(&mut owed) {
                self.terminate(child)?;
            }
            if self.kill_at.is_none() && self.late() {
                self.terminate(child)?;
            } else if self.kill_at.is_some_and(|kill_at| now >= kill_at) {
                let _ = Self::kill(child);
            }
            let until = self.kill_at.or(self.deadline);
            let left = until.map_or(process::POLL, |until| until.saturating_duration_since(now));
            blocked.pause(pause.min(left.max(Duration::from_millis(10))))?;
            pause = (pause * 2).min(process::POLL);
        }
    }
}

/// `create_log` creates the file of mode 0600 that takes one output stream of a command.
fn create_log(path: &Path) -> io::Result<File> {
    create_new(path, 0o600)
}

#[cfg(test)]
#[path = "stopper_tests.rs"]
mod tests;
