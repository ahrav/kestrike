//! The judge tool catches SIGXFSZ before judging one row with the supplied family on the process's
//! own standard output and standard error. It wraps the usage for the terminal on standard output
//! where `COLUMNS` names no width, as the script's argument reader does.

use std::ffi::OsString;
use std::io;
use std::os::fd::{AsFd as _, AsRawFd as _, BorrowedFd};
use std::path::Path;

use crate::stream::{Unbuffered, catch_file_size_signal, emit};
use crate::tools::chaos_validate_contract::closed_at_start;

use super::core::judge::judge_on;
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

/// `run` judges the row `args` name with `family`, under the receipt command word `tool`, and returns
/// the judgement's exit. Where SIGXFSZ cannot be caught, `run` writes one line on standard error and
/// returns 2, or 120 where that line fails. Where the process started without descriptor 2, the
/// judgement writes its lines for standard error to [`Closed`]. The judgement writes standard
/// output through [`Unbuffered`], so a write that descriptor 1 refuses reaches the judgement as
/// the script's `os.write` raises it.
pub fn run(tool: &str, top: &Path, args: &[OsString], family: &mut dyn Family) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        let line = format!("{tool}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| INVALID.exit());
    }
    let start = Start { top, tool };
    let stdout = io::stdout();
    let terminal = columns_on(stdout.as_fd());
    let mut out = Unbuffered(stdout.as_fd());
    let (mut closed, mut stderr) = (Closed, io::stderr().lock());
    let err: &mut dyn io::Write = match closed_at_start(2) {
        true => &mut closed,
        false => &mut stderr,
    };
    judge_on(&start, args, family, &mut out, err, terminal)
}

#[cfg(test)]
#[path = "tool_tests.rs"]
mod tests;
