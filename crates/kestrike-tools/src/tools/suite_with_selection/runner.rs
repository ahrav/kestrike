//! The runner's entry: the tool as the program through which Cargo starts a test program of a stream.
//!
//! A call of a stream that starts test programs carries a runner word that names this binary, so Cargo
//! starts each test program of the call as
//! `kestrike-tools TOP suite-with-selection --test-program-runner FILE PROGRAM [ARGUMENT...]`. The entry
//! opens FILE, the stream's standard-error file, for appending, makes it the program's standard error and
//! replaces itself with the program. The program keeps the process id that Cargo waits for, and it gets
//! its environment, the names in their order and the values, its arguments, its working directory, its
//! standard input and its standard output as Cargo gave them to the entry: the entry sets, removes and
//! reorders no variable. A host's shell in the entry's place hands the program another environment:
//! bash exports its variables in an order of its own and adds `PWD` and `SHLVL`.
//!
//! The entry makes no file. The tool makes FILE before it starts the stream, so a FILE that is absent
//! belongs to a tool that has ended and removed its directory, and the program does not start. The
//! entry follows no link at FILE's name and takes FILE only where it is a regular file of the entry's
//! effective user that has one name: a link, a FIFO, a device, a file of another user and a file that
//! a second name reaches are each refused. The entry looks at the name first and opens only what is a
//! regular file there, and that open waits for no reader should a FIFO have taken the name between
//! the two. These checks
//! hold against an entry that another user or a link put at FILE's name. They do not hold against a
//! process of the entry's own user that puts another regular file of that user there, and they do not
//! tie FILE to the run that named it.
//!
//! The program is started by one `execve` of its path, or of each candidate path of a bare name, through
//! the crate's `process::exec_last`: a file that the kernel refuses to run is a failed start, and no shell
//! reads it. Where FILE is refused or cannot be opened, or the program cannot be started, the entry
//! writes one line to the standard error it was started with and returns above 0, so Cargo reports the
//! test program as failed and its call ends above 0. It writes that line with SIGXFSZ caught and
//! SIGPIPE ignored, so a standard error that takes no byte fails the write and the entry still returns
//! its status; a program that starts gets neither setting.

use std::cell::Cell;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

use super::NAME;
use crate::process::{Environment, exec_last};
use crate::stream::catch_file_size_signal;

/// The tool's first word that marks the runner's entry. `cargo test` takes no such word, so no word
/// that a caller gives the tool for Cargo reads as it.
pub(super) const ENTRY: &str = "--test-program-runner";

/// Opens `file` for appending, as the module states: the name holds a regular file, no link at it is
/// followed, the open waits for no reader, and the file is a regular file of the entry's effective
/// user with one name. The file it returns is a second open of the file the checks read, made through
/// the first one's entry in the calling thread's descriptor table and held to its device and inode,
/// without the flag under which the first open did not wait.
fn appended(file: &Path) -> io::Result<File> {
    if !fs::symlink_metadata(file)?.is_file() {
        return Err(io::Error::other("it is no regular file"));
    }
    let checked = OpenOptions::new()
        .append(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file)?;
    let found = checked.metadata()?;
    // SAFETY: `geteuid` takes no argument, touches no memory of the caller and always succeeds.
    let user = unsafe { libc::geteuid() };
    if !found.is_file() {
        return Err(io::Error::other("it is no regular file"));
    }
    if found.uid() != user {
        return Err(io::Error::other("it is a file of another user"));
    }
    match found.nlink() {
        1 => {}
        0 => return Err(io::Error::other("it has no name")),
        _ => return Err(io::Error::other("it has more than one name")),
    }
    let again = OpenOptions::new()
        .append(true)
        .open(format!("/proc/thread-self/fd/{}", checked.as_raw_fd()))?;
    let second = again.metadata()?;
    if (second.dev(), second.ino()) != (found.dev(), found.ino()) {
        return Err(io::Error::other("its second open reached another file"));
    }
    Ok(again)
}

/// Runs the entry over the words behind [`ENTRY`]: FILE, PROGRAM and the program's arguments. It
/// returns only where the program did not start, behind one line on the standard error the entry was
/// started with: 2 where the words name no file and program, 1 where FILE is refused or cannot be
/// opened for appending, and 126 where the program cannot be started, a program that is not found
/// among them.
pub(super) fn run(words: &[OsString]) -> u8 {
    // The entry's own standard error, held apart: where the replacement fails, descriptor 2 may by
    // then be FILE. The copy closes on the replacement, so the program does not inherit it. Where
    // the copy cannot be made, the line goes to descriptor 2 while that is still the entry's own, and
    // is dropped behind the try of the replacement. The line is written with SIGXFSZ caught and
    // SIGPIPE ignored: the standard library sets SIGPIPE to its default ahead of the replacement, and
    // under either default a write that moves no byte ends the entry by the signal, with no status.
    let inherited = io::stderr().as_fd().try_clone_to_owned().map(File::from);
    let replaced = Cell::new(false);
    let say = |line: String| {
        let _ = catch_file_size_signal();
        // SAFETY: `signal` sets the disposition of SIGPIPE to ignore, which runs no handler.
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
        let _ = match inherited.as_ref() {
            Ok(mut stream) => stream.write_all(line.as_bytes()),
            Err(_) if replaced.get() => Ok(()),
            Err(_) => io::stderr().write_all(line.as_bytes()),
        };
    };
    let [file, program, arguments @ ..] = words else {
        say(format!(
            "{NAME}: usage: {NAME} {ENTRY} FILE PROGRAM [ARGUMENT...]\n"
        ));
        return 2;
    };
    let shown = Path::new(program).display();
    let errors = match appended(Path::new(file)) {
        Ok(errors) => errors,
        Err(error) => {
            say(format!(
                "{NAME}: cannot open {} for the standard error of {shown}: {error}\n",
                Path::new(file).display()
            ));
            return 1;
        }
    };
    let mut start = Command::new(program);
    start.args(arguments).stderr(errors);
    replaced.set(true);
    let error = match exec_last(&mut start, Environment::Inherited) {
        Ok(()) => start.exec(),
        Err(error) => error,
    };
    say(format!("{NAME}: cannot start {shown}: {error}\n"));
    126
}
