//! The judge tool catches SIGXFSZ before judging one row with the supplied family on the process's
//! own standard output and standard error. It wraps the usage for the terminal on standard output
//! where `COLUMNS` names no width, as the script's argument reader does.

use std::ffi::{CStr, CString, OsString};
use std::io;
use std::os::fd::{AsFd as _, AsRawFd as _, BorrowedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use crate::stream::{Unbuffered, catch_file_size_signal, emit};
use crate::tools::chaos_validate_contract::{arm_on, arm_removing, closed_at_start, disarm};

use super::core::judge::{Fault, arm_through, judge_on};
use super::core::{Family, INVALID, Start};

/// `columns_on` asks the terminal on `descriptor` for its window size and gives its columns, or
/// `None` where the descriptor is no terminal.
fn columns_on(descriptor: BorrowedFd<'_>) -> Option<u16> {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `descriptor` is open, and `TIOCGWINSZ` writes one `winsize` through the pointer,
    // which names `size` for the length of the call.
    let answered = unsafe { libc::ioctl(descriptor.as_raw_fd(), libc::TIOCGWINSZ, &raw mut size) };
    (answered == 0).then_some(size.ws_col)
}

/// A standard stream the process started without, which the script's interpreter holds as `None`:
/// each write fails with `EBADF`.
struct Closed;

impl io::Write for Closed {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(libc::EBADF))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `localized` sets the process's character-type locale as the script's interpreter does at its
/// start: from the environment, and from the first of `C.UTF-8`, `C.utf8` and `UTF-8` the C
/// library accepts where the environment selects the `C` locale and `LC_ALL` is unset or empty.
/// The C library maps the host's locale archive for a locale it finds there, as it does for the
/// interpreter. The mapping counts toward the judge's address space limit.
fn localized() {
    // SAFETY: `setlocale` reads a NUL-terminated string and the environment. `run` calls
    // `localized` ahead of the judgement, on the one thread the tool's process runs.
    unsafe { libc::setlocale(libc::LC_CTYPE, c"".as_ptr()) };
    // SAFETY: a null name asks `setlocale` for the current locale's name, which it returns as
    // a NUL-terminated string, or null.
    let current = unsafe { libc::setlocale(libc::LC_CTYPE, std::ptr::null()) };
    // SAFETY: a non-null `current` is a NUL-terminated string that lives until the next call
    // of `setlocale`, which occurs after the comparison.
    let legacy = !current.is_null() && unsafe { CStr::from_ptr(current) } == c"C";
    let overridden = std::env::var_os("LC_ALL").is_some_and(|value| !value.is_empty());
    if !legacy || overridden {
        return;
    }
    for target in [c"C.UTF-8", c"C.utf8", c"UTF-8"] {
        // SAFETY: `target` is a NUL-terminated string, read on the tool's one thread.
        if !unsafe { libc::setlocale(libc::LC_CTYPE, target.as_ptr()) }.is_null() {
            return;
        }
    }
}

/// `arm` installs `fault` in the binary's allocator. It leaks the line and, when `fault.created`
/// supplies a name that `CString::new` accepts, the receipt's name, which the allocator reads at
/// a failed allocation on any thread.
fn arm(fault: Fault<'_>) {
    let line: &'static str = Box::leak(fault.line.into_boxed_str());
    let created = fault.created.and_then(|(folder, name)| {
        let name = CString::new(name.as_bytes()).ok()?;
        Some((folder.as_raw_fd(), &*Box::leak(name.into_boxed_c_str())))
    });
    match created {
        Some((folder, name)) => arm_removing(fault.descriptor, line, fault.exit, folder, name),
        None => arm_on(fault.descriptor, line, fault.exit),
    }
}

/// `run` judges the row `args` name with `family`, under the receipt command word `tool`, and returns
/// the judgement's exit. Where SIGXFSZ cannot be caught, `run` writes one line on standard error and
/// returns 2, or 120 where that line fails. Where the process started without descriptor 2, the
/// judgement writes its lines for standard error to [`Closed`]. The judgement writes standard
/// output through [`Unbuffered`], so a write that descriptor 1 refuses reaches the judgement as
/// the script's `os.write` raises it.
///
/// `run` arms the binary's allocator before calling `judge_on` and disarms the allocator when
/// `judge_on` returns. An allocation
/// the system refuses outside the judges' fallible reservations ends the process with the
/// script's result for a `MemoryError` raised at that stage: the start line and exit 2 while the
/// arguments are read; the last line of the interpreter's traceback, `MemoryError`, on
/// descriptor 2 and exit 1 while the judge's sources are hashed at the start, the receipt's
/// directory is opened or the digest pass reads; the verdict line
/// `<row>: invalid: judge fault: MemoryError: ` with the family's scope sentence on descriptor 1
/// and exit 2 from the ledger's read to the family's decision; and
/// `<row>: cannot report the verdict: MemoryError` on descriptor 2 and exit 2 behind the digest
/// pass, with a receipt created by then removed.
pub fn run(tool: &str, top: &Path, args: &[OsString], family: &mut dyn Family) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        let line = format!("{tool}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| INVALID.exit());
    }
    localized();
    arm_through(arm);
    arm(Fault {
        descriptor: libc::STDERR_FILENO,
        line: format!("start the judge as {tool} <row-id> --evidence DIR [--receipt FILE]\n"),
        exit: INVALID.exit(),
        created: None,
    });
    let start = Start { top, tool };
    let stdout = io::stdout();
    let terminal = columns_on(stdout.as_fd());
    let mut out = Unbuffered(stdout.as_fd());
    let (mut closed, mut stderr) = (Closed, io::stderr().lock());
    let err: &mut dyn io::Write = match closed_at_start(2) {
        true => &mut closed,
        false => &mut stderr,
    };
    let exit = judge_on(&start, args, family, &mut out, err, terminal);
    disarm();
    exit
}

#[cfg(test)]
#[path = "tool_tests.rs"]
mod tests;
