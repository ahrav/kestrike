//! The tool `start-form-overlays` compiles each overlay of the tree over its start commit. Two
//! directories of the tree are built a second time for a baseline's measure: laid over an old start
//! commit with one file exchanged for its start form. A file of such a directory that names an item
//! the start commit lacks compiles in the tree of `HEAD` and passes every other check, and this
//! tool is the one that refuses it. For each row of its table (`table.rs`), or for the one row that
//! its argument names, it makes the start tree as a worktree in a scratch directory, lays `HEAD`'s
//! blobs through the lay of the tool `baseline-executor`, and runs `cargo check` of the package's
//! library test target there, with the test profile's debug assertions on and then off.
//!
//! One line a row goes to standard output, `ROW: compiles over START`, or one line for each error:
//! `ROW: FILE:LINE: ERROR` for an error in a laid file, with the file as `HEAD` names it, and
//! `ROW: no verdict: CAUSE` for a row the tool could not judge. The tool exits 0 where every row
//! that it checks compiles, 1 where a row has an error in a laid file, 3 where a row got no verdict
//! and none has such an error, 2 behind its usage line, 128 plus the signal's number behind a
//! recorded SIGINT, SIGTERM or SIGHUP, and 120 where standard output takes no line. A pass says that
//! the library test target of each row compiles in both passes: the tool generates no code, links
//! nothing and runs no case.

pub const NAME: &str = "start-form-overlays";

#[cfg(target_os = "linux")]
mod check;
#[cfg(target_os = "linux")]
mod install;
#[cfg(target_os = "linux")]
mod lock;
#[cfg(target_os = "linux")]
mod messages;
#[cfg(target_os = "linux")]
mod table;
#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
const USAGE: &str = "usage: start-form-overlays [cell|io2]";

/// `run` checks the rows of the tool's table that `args` asks for, in the checkout at `top`: each
/// row where `args` is empty, and the row of that name where it holds one name.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::environ::Environ;
    use crate::process::{INTERRUPT, install_handlers};
    use crate::stream::{Unbuffered, catch_file_size_signal, emit};

    let refusal = |line: String| emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    if let Err(error) = catch_file_size_signal() {
        return refusal(format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"));
    }
    let Some(rows) = table::asked(args) else {
        return refusal(format!("{USAGE}\n"));
    };
    if let Err(error) = install_handlers() {
        return refusal(format!("{NAME}: the signal handlers: {error}\n"));
    }
    let caller: Environ = std::env::vars_os().collect();
    let run = check::Run {
        rows,
        top,
        caller: &caller,
        image: std::ffi::OsStr::new("/proc/self/exe"),
        limit: check::LIMIT,
        interrupt: &INTERRUPT,
        stop: check::STOP,
    };
    check::checked(
        &run,
        &mut Unbuffered(io::stdout().as_fd()),
        &mut Unbuffered(io::stderr().as_fd()),
    )
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"start-form-overlays: error: the run needs Linux\n");
    2
}
