//! The tool `start-form-overlays` compiles each overlay of the tree over its start commit. Two
//! directories of the tree are built a second time for a baseline's measure: laid over an old start
//! commit with one file exchanged for its start form. A file of such a directory that names an item
//! the start commit lacks compiles in the tree of `HEAD` and passes every other check, and this
//! tool is the one that refuses it: for each row of its table (`table.rs`) it makes the start tree
//! as a worktree in a scratch directory, lays `HEAD`'s blobs through the lay of the tool
//! `baseline-executor`, and runs `cargo check` of the package's library test target there, with
//! the test profile's debug assertions on and then off. A pass counts as compiled only on what
//! shows it: the build ends well and names no error, Cargo's messages hold the closing line of a
//! build that succeeded and the one artifact line of the row's own unit, that line states the
//! debug assertions the pass asked for, and the record the compiler wrote beside the unit's
//! `.rmeta` file holds a rule for that file and names the exchanged file and each other laid
//! source file of the row, but those the row states as read by no build of its start form, of
//! which it names none. A build
//! that ends well without one of them gives the row no verdict.
//!
//! One line a row goes to standard output, `ROW: compiles over START: the build read N laid
//! source files, and the row states M as unread`, or one line for each error:
//! `ROW: FILE:LINE: ERROR` for an error in a laid file, with the file as `HEAD` names it, and
//! `ROW: no verdict: CAUSE` for a row the tool could not judge. The tool exits 0 where every row
//! compiles, 1 where a row has an error in a laid file, 3 where a row got no verdict and none has
//! such an error, 2 behind its usage line, 128 plus the signal's number behind a recorded SIGINT,
//! SIGTERM or SIGHUP, and 120 where standard output takes no line. A pass says that both library
//! test targets compile in both passes: the tool generates no code, links nothing and runs no case.
//!
//! Two limits stand on what the record shows. It says that the compiler read a file, and not by
//! which road: a file that a source takes in as text alone, by `include_str!`, meets the record's
//! rule and is shown as read, not as compiled. Three laid files are known to be named that way
//! alone: the cell's `binding_start.rs` under its own name, its `binding/kinds.rs`, and
//! `cell_form.start.rs` of the row `io2`. Each row's exchanged file is taken in that way as
//! well: `binding.rs` by `binding_tests.rs` and `arrival_tests.rs` of the cell, and
//! `cell_form.rs` by `measure_tests.rs` and `pass_tests.rs` of `io2`. So the exchanged file's
//! name in the record shows that the compiler read it, and does not show that it was compiled
//! as a module. And a laid source file that the compiler reads in no build of the start form
//! stands in no record, and the build shows nothing about it. A row states each such file by name
//! (`unread` of `table.rs`), and the tool holds that list as a set of the row's laid source
//! files: an entry that is no such file or that stands twice, a laid source file off the list
//! that the record does not name, and one on the list that the record names each give
//! the row no verdict. The row `io2` states none, so the record has to name each of its laid
//! source files. The row `cell` states fifteen, the files of the modules that `binding.rs` of
//! `HEAD` declares below `binding/` but for `binding/kinds.rs`: the start form that lies at
//! `binding.rs` in the start tree holds no `mod` line, so no build of it reads them, and the
//! record has to name every other laid source file of the cell.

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
const USAGE: &str = "usage: start-form-overlays";

/// `run` checks each row of the tool's table in the checkout at `top`. It takes no argument.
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
    if !args.is_empty() {
        return refusal(format!("{USAGE}\n"));
    }
    if let Err(error) = install_handlers() {
        return refusal(format!("{NAME}: the signal handlers: {error}\n"));
    }
    let caller: Environ = std::env::vars_os().collect();
    let run = check::Run {
        rows: &table::ROWS,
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
