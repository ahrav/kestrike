//! `run` checks the chaos contract with the arguments and the environment the process is given. It
//! catches SIGXFSZ first, so a write past the soft file size limit fails with `EFBIG` and reaches the
//! validator's refusal of a failed write. It wraps the usage and the help for the terminal on
//! standard output where `COLUMNS` names no width, as the script's argument reader does. A standard
//! descriptor that was closed at startup denotes an unavailable validator stream, as the
//! script's interpreter holds `None` for it. On Linux, `record` identifies standard descriptors
//! closed at startup; on other targets, each standard descriptor reads as open. `run` sets the
//! validator's codec before the first contract check. On Linux, `codec` reads the codeset of the
//! locale the environment names; on other targets, and where the environment names no installed
//! locale or names `C` or `POSIX`, the codec stays UTF-8.

use std::alloc::{GlobalAlloc, Layout};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::chaos_contract::locale::Codec;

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

/// `ARMED` holds the line from the first call to [`arm`].
static ARMED: OnceLock<&'static str> = OnceLock::new();

/// `arm` makes each [`Refusing`] allocator of the process end the process at a failed allocation,
/// after attempting to write `line` to the selected descriptor, if one exists. The first call
/// sets the line for the process.
pub fn arm(line: &'static str) {
    let _ = ARMED.set(line);
}

/// `refused` returns while no tool has armed the allocator. Armed, it writes the line of [`arm`]
/// where the script's `print(file=sys.stderr)` writes: on descriptor 2, on descriptor 1 where the
/// process started without descriptor 2, and nowhere where it started without both. It then ends
/// the process with status 2 after completing or skipping output. It retries `EINTR` and exits
/// with status 120 if `write` returns zero or reports another error.
fn refused() {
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
/// process once a tool has called [`arm`], as the script ends at a `MemoryError`. The binary
/// registers a `Refusing` over the system allocator.
pub struct Refusing<A>(pub A);

// SAFETY: every method passes its arguments to the inner allocator unchanged and returns the inner
// allocator's result, so the contract a caller must keep and the blocks a caller gets are the
// inner allocator's. `refused` allocates nothing and does not unwind. `refused` returns
// immediately if `ARMED` is unset. Otherwise, it checks descriptor 2 and checks descriptor 1 only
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

/// `codeset` gives `nl_langinfo(CODESET)` of the locale `name`, and `None` where `newlocale`
/// builds no locale for `name`. The query leaves the process's own locale as it is.
#[cfg(target_os = "linux")]
fn codeset(name: &std::ffi::OsStr) -> Option<String> {
    use std::os::unix::ffi::OsStrExt as _;

    let name = std::ffi::CString::new(name.as_bytes()).ok()?;
    // SAFETY: `newlocale` reads the NUL-terminated `name`, which lives through the call, and
    // takes a null base. `nl_langinfo_l` returns a NUL-terminated string the locale object owns,
    // and `codeset` copies the string before calling `freelocale` once.
    unsafe {
        let locale = libc::newlocale(libc::LC_CTYPE_MASK, name.as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return None;
        }
        let found = libc::nl_langinfo_l(libc::CODESET, locale);
        let codeset = (!found.is_null()).then(|| {
            std::ffi::CStr::from_ptr(found)
                .to_string_lossy()
                .into_owned()
        });
        libc::freelocale(locale);
        codeset
    }
}

#[cfg(not(target_os = "linux"))]
fn codeset(_name: &std::ffi::OsStr) -> Option<String> {
    None
}

/// `codec` gives the codec of the locale that `LC_ALL`, `LC_CTYPE` or `LANG` names, the first of
/// them that is set and nonempty, and `None`, which leaves UTF-8, where none is, where the name is
/// `C` or `POSIX` and where [`codeset`] gives `None`.
///
/// # Errors
///
/// `codec` returns the [`Unknown`] of [`Codec::named`].
///
/// [`Unknown`]: crate::chaos_contract::locale::Unknown
/// [`Codec::named`]: crate::chaos_contract::locale::Codec::named
fn codec() -> Result<Option<Codec>, crate::chaos_contract::locale::Unknown> {
    let name = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(std::env::var_os)
        .find(|value| !value.is_empty());
    match name.filter(|name| name != "C" && name != "POSIX") {
        Some(name) => codeset(&name)
            .map(|codeset| Codec::named(&codeset))
            .transpose(),
        None => Ok(None),
    }
}

/// Where SIGXFSZ cannot be caught, `run` writes one line on standard error and returns 2, or 120
/// if `emit` returns an error. Where [`closed_at_start`] holds for descriptor 0, `run` marks the
/// null device the runtime opened there close-on-exec, so a Git child starts without the
/// descriptor, as under the script; where the mark fails, `run` ends as for SIGXFSZ. Where
/// [`codec`] returns an error, `run` names the codeset in one line on standard error and ends the
/// same way.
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
    // SAFETY: `fcntl` with `F_SETFD` takes a descriptor number and a flag and reads no memory of
    // the caller.
    if closed_at_start(0)
        && unsafe { libc::fcntl(libc::STDIN_FILENO, libc::F_SETFD, libc::FD_CLOEXEC) } != 0
    {
        let error = io::Error::last_os_error();
        let line = format!("{NAME}: descriptor 0 cannot be marked close-on-exec: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    match codec() {
        Ok(Some(codec)) => crate::chaos_contract::locale::set(codec),
        Ok(None) => {}
        Err(unknown) => {
            let line = format!(
                "{NAME}: the validator holds no codec for the locale's codeset {}\n",
                unknown.0
            );
            return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
        }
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
