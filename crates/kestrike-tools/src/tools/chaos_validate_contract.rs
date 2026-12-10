//! `run` checks the chaos contract with the arguments and the environment the process is given. It
//! catches SIGXFSZ first, so a write past the soft file size limit fails with `EFBIG` and reaches the
//! validator's refusal of a failed write. It wraps the usage and the help for the terminal on
//! standard output where `COLUMNS` names no width, as the script's argument reader does. A standard
//! descriptor that was closed at startup denotes an unavailable validator stream, as the
//! script's interpreter holds `None` for it. On Linux, `record` identifies standard descriptors
//! closed at startup; on other targets, each standard descriptor reads as open. `run` sets the
//! validator's codec at startup after arming its allocator and catching SIGXFSZ. On Linux, `locale::of_environment` reads the
//! codeset of the
//! locale the environment names; on other targets, and where the environment names no installed
//! locale or names `C` or `POSIX`, the codec stays UTF-8. Under ARMSCII-8, EUC-TW or
//! GEORGIAN-PS, `run` writes the script interpreter's startup text and returns 1. Under another
//! codeset without a codec, `run` writes a line of its own and returns 2.

use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::chaos_contract::locale::{Codec, Unknown, of_environment};

pub const NAME: &str = "chaos-validate-contract";

/// `CLOSED[fd]` holds once [`record`] has found descriptor `fd` closed.
static CLOSED: [AtomicBool; 3] = [
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
];

/// `record` stores in [`CLOSED`] which of the descriptors 0, 1 and 2 the process started without.
/// The Rust runtime opens the null device on each such descriptor before `main`, so `record`
/// checks the descriptors during `.init_array` processing, before Rust initializes them. It is
/// registered on Linux; on another target [`closed_at_start`] reads each descriptor as open and
/// the validator writes to the null device the runtime opened.
#[cfg(target_os = "linux")]
extern "C" fn record() {
    for (fd, closed) in (0..).zip(&CLOSED) {
        // SAFETY: `fcntl` with `F_GETFD` takes a descriptor number and reads no memory of the
        // caller.
        let absent = unsafe { libc::fcntl(fd, libc::F_GETFD) } == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::EBADF);
        closed.store(absent, Ordering::Relaxed);
    }
}

/// On Linux, `.init_array` schedules `record` before Rust initializes the standard descriptors.
#[cfg(target_os = "linux")]
#[used]
#[unsafe(link_section = ".init_array")]
static RECORD: extern "C" fn() = record;

/// `closed_at_start` holds where the process started without descriptor `fd`, one of 0, 1 and 2,
/// on Linux, and gives `false` on every other target.
pub fn closed_at_start(fd: usize) -> bool {
    CLOSED
        .get(fd)
        .is_some_and(|closed| closed.load(Ordering::Relaxed))
}

/// The script prints `EXHAUSTED` for an uncaught `MemoryError`.
pub const EXHAUSTED: &str =
    "validate_contract: the check itself failed and decided nothing: MemoryError: \n";

thread_local! {
    /// The number of [`fallible`] calls the thread is inside.
    static EXEMPT: Cell<usize> = const { Cell::new(0) };
}

/// `fallible` runs `work` with the calling thread exempt from the armed ending: an allocation
/// that fails inside `work` returns null to its caller, so a reservation through `try_reserve`
/// gives its error to the code that asked. An allocation that fails in infallible code inside
/// `work` ends the process through the allocation error handler. Calls nest.
pub fn fallible<T>(work: impl FnOnce() -> T) -> T {
    /// `Leave` releases one exemption level when `work` returns or unwinds.
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            let _ = EXEMPT.try_with(|depth| depth.set(depth.get().saturating_sub(1)));
        }
    }
    EXEMPT.with(|depth| depth.set(depth.get().saturating_add(1)));
    let _leave = Leave;
    work()
}

/// `ARMED` holds the line from the first call to [`arm`].
static ARMED: OnceLock<&'static str> = OnceLock::new();

/// The first caller sets the diagnostic for an allocation failure outside [`fallible`].
pub fn arm(line: &'static str) {
    let _ = ARMED.set(line);
}

/// `refused` returns inside [`fallible`] or while the allocator is unarmed. Otherwise it writes the line of [`arm`]
/// where the script's `print(file=sys.stderr)` writes: on descriptor 2, on descriptor 1 where the
/// process started without descriptor 2, and nowhere where it started without both. It then ends
/// the process with status 2 after completing or skipping output. It retries `EINTR` and exits
/// with status 120 if `write` returns zero or reports another error.
fn refused() {
    if EXEMPT.try_with(Cell::get).is_ok_and(|depth| depth > 0) {
        return;
    }
    let Some(line) = ARMED.get() else {
        return;
    };
    let stream = [libc::STDERR_FILENO, libc::STDOUT_FILENO]
        .into_iter()
        .find(|fd| !closed_at_start(usize::try_from(*fd).unwrap_or(usize::MAX)));
    let mut code = 2;
    let mut rest = line.as_bytes();
    while let Some(fd) = stream
        && !rest.is_empty()
    {
        // SAFETY: `rest` is an initialized slice that outlives the call, and the count is its
        // length.
        let wrote = unsafe { libc::write(fd, rest.as_ptr().cast(), rest.len()) };
        match usize::try_from(wrote) {
            Ok(wrote) if wrote > 0 => rest = &rest[wrote.min(rest.len())..],
            Err(_) if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) => {}
            _ => {
                code = 120;
                break;
            }
        }
    }
    // SAFETY: `_exit` takes an integer and does not return.
    unsafe { libc::_exit(code) }
}

/// `Refusing` passes each call to the allocator it holds and returns that allocator's result. A
/// null result of `alloc`, `alloc_zeroed` or `realloc` goes to [`refused`] first, which ends the
/// process outside [`fallible`] once a tool has called [`arm`]. The binary
/// registers a `Refusing` over the system allocator.
pub struct Refusing<A>(pub A);

// SAFETY: every method passes its arguments to the inner allocator unchanged and returns the inner
// allocator's result, so the contract a caller must keep and the blocks a caller gets are the
// inner allocator's. `refused` allocates nothing and does not unwind. `refused` returns
// immediately if `EXEMPT` reports a positive depth or `ARMED` is unset. Otherwise, it checks descriptor 2 and checks descriptor 1 only
// if descriptor 2 was closed at startup. `refused` calls `write` before `_exit` only if the line
// is nonempty and a descriptor is available.
unsafe impl<A: GlobalAlloc> GlobalAlloc for Refusing<A> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let block = unsafe { self.0.alloc(layout) };
        if block.is_null() {
            refused();
        }
        block
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let block = unsafe { self.0.alloc_zeroed(layout) };
        if block.is_null() {
            refused();
        }
        block
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let grown = unsafe { self.0.realloc(block, layout, size) };
        if grown.is_null() {
            refused();
        }
        grown
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        unsafe { self.0.dealloc(block, layout) }
    }
}

/// `terminal` asks the terminal on descriptor 1 for its window size and gives its columns, or
/// `None` where the descriptor is no terminal.
fn terminal() -> Option<u16> {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `TIOCGWINSZ` writes one `winsize` through the pointer, which names `size` for the
    // length of the call.
    let answered = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &raw mut size) };
    (answered == 0).then_some(size.ws_col)
}

/// `block_size` gives the block size the status of descriptor 1 names, and 8,192 where the
/// status call fails or names a size of 1 or less, as Python sizes the buffer of `sys.stdout`.
fn block_size() -> usize {
    let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `fstat` writes one `libc::stat` behind the pointer, which points to storage of this
    // frame.
    if unsafe { libc::fstat(libc::STDOUT_FILENO, status.as_mut_ptr()) } != 0 {
        return crate::chaos_contract::streams::CHUNK;
    }
    // SAFETY: `fstat` returned 0, so it wrote the whole structure.
    let size = unsafe { status.assume_init() }.st_blksize;
    usize::try_from(size)
        .ok()
        .filter(|size| *size > 1)
        .unwrap_or(crate::chaos_contract::streams::CHUNK)
}

/// `unstarted` gives the text a root writes on standard error for `unknown`. For a codeset with
/// [`Unknown::startup`], the second member is [`Unknown::EXIT`], the root's exit status even if
/// the write fails. For any other codeset it is `None`.
fn unstarted(tool: &str, holder: &str, unknown: &Unknown) -> (String, Option<u8>) {
    match unknown.startup() {
        Some(lines) => (lines, Some(Unknown::EXIT)),
        None => {
            let codeset = &unknown.0;
            let line =
                format!("{tool}: the {holder} holds no codec for the locale's codeset {codeset}\n");
            (line, None)
        }
    }
}

/// `codec_at_start` reads the codec of the locale the environment names, for the root of `tool`
/// to pass to `locale::set`.
///
/// # Errors
///
/// `codec_at_start` returns the exit status of the root for a codeset `of_environment` has no
/// codec for. For a codeset with [`Unknown::startup`], `codec_at_start` writes the startup text
/// to standard error and returns [`Unknown::EXIT`] (1) even if the write fails, matching the
/// interpreter. For any other codeset it writes
/// `<tool>: the <holder> holds no codec for the locale's codeset <name>` on standard error and
/// returns 2, or 120 if `emit` returns an error.
pub fn codec_at_start(tool: &str, holder: &str) -> Result<Option<Codec>, u8> {
    use std::os::fd::AsFd as _;

    use crate::stream::emit;

    let unknown = match of_environment() {
        Ok(codec) => return Ok(codec),
        Err(unknown) => unknown,
    };
    let (text, fixed) = unstarted(tool, holder, &unknown);
    let written = emit(std::io::stderr().as_fd(), &text);
    Err(fixed.unwrap_or_else(|| written.map_or(120, |()| 2)))
}

/// `run` arms the allocator and catches SIGXFSZ. Where SIGXFSZ cannot be caught, `run` writes
/// one line on standard error and returns 2, or 120 if `emit` returns an error. `run` then
/// calls [`codec_at_start`] and returns its exit status for a codeset without a codec, as the
/// script's interpreter ends before the script starts. Where [`closed_at_start`] holds for descriptor 0, `run` marks the
/// null device the runtime opened there close-on-exec, so a Git child starts without the
/// descriptor, as under the script; where the mark fails, `run` ends as for SIGXFSZ.
pub fn run(_top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd as _;

    use crate::chaos_contract::streams::Streams;
    use crate::stream::{Unbuffered, catch_file_size_signal, emit};

    arm(EXHAUSTED);
    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    match codec_at_start(NAME, "validator") {
        Ok(Some(codec)) => crate::chaos_contract::locale::set(codec),
        Ok(None) => {}
        Err(exit) => return exit,
    }
    // SAFETY: `fcntl` with `F_SETFD` takes a descriptor number and a flag and reads no memory of
    // the caller.
    if closed_at_start(0)
        && unsafe { libc::fcntl(libc::STDIN_FILENO, libc::F_SETFD, libc::FD_CLOEXEC) } != 0
    {
        let error = io::Error::last_os_error();
        let line = format!("{NAME}: descriptor 0 cannot be marked close-on-exec: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    let environ: crate::environ::Environ = std::env::vars_os().collect();
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let mut out = Unbuffered(stdout.as_fd());
    let mut err = Unbuffered(stderr.as_fd());
    // SAFETY: `isatty` takes a descriptor number and reads no memory of the caller.
    let lines = unsafe { libc::isatty(libc::STDOUT_FILENO) } == 1;
    let streams = Streams {
        out: (!closed_at_start(1)).then_some(&mut out as &mut dyn io::Write),
        err: (!closed_at_start(2)).then_some(&mut err as &mut dyn io::Write),
        block: block_size(),
        lines,
    };
    crate::chaos_contract::entry::run_with(NAME, args, &environ, terminal(), streams)
}

#[cfg(test)]
#[path = "../chaos_contract/tool_root_tests.rs"]
mod tests;
