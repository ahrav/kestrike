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
//! bash exports its variables in an order of its own, names the working directory in `PWD` and sets
//! `SHELL`.
//!
//! The entry makes no file. The tool makes FILE before it starts the stream, so a FILE that is absent
//! belongs to a tool that has ended and removed its directory, and the program does not start. Where
//! FILE cannot be opened or the program cannot be started, the entry writes one line to the standard
//! error it was started with and returns above 0, so Cargo reports the test program as failed and its
//! call ends above 0.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

use super::NAME;

/// The tool's first word that marks the runner's entry. `cargo test` takes no such word, so no word
/// that a caller gives the tool for Cargo reads as it.
pub(super) const ENTRY: &str = "--test-program-runner";

/// Runs the entry over the words behind [`ENTRY`]: FILE, PROGRAM and the program's arguments. It
/// returns only where the program did not start, behind one line on the standard error the entry was
/// started with: 2 where the words name no file and program, 1 where FILE cannot be opened for
/// appending, 127 where the program is not found and 126 where it cannot be started for another
/// reason.
pub(super) fn run(words: &[OsString]) -> u8 {
    // The entry's own standard error, held apart: where the replacement fails, descriptor 2 may by
    // then be FILE. The copy closes on the replacement, so the program does not inherit it.
    let inherited = io::stderr().as_fd().try_clone_to_owned().map(File::from);
    let say = |line: String| {
        if let Ok(mut stream) = inherited.as_ref() {
            let _ = stream.write_all(line.as_bytes());
        }
    };
    let [file, program, arguments @ ..] = words else {
        say(format!(
            "{NAME}: usage: {NAME} {ENTRY} FILE PROGRAM [ARGUMENT...]\n"
        ));
        return 2;
    };
    let shown = Path::new(program).display();
    let errors = match OpenOptions::new().append(true).open(file) {
        Ok(errors) => errors,
        Err(error) => {
            say(format!(
                "{NAME}: cannot open {} for the standard error of {shown}: {error}\n",
                Path::new(file).display()
            ));
            return 1;
        }
    };
    let error = Command::new(program).args(arguments).stderr(errors).exec();
    say(format!("{NAME}: cannot start {shown}: {error}\n"));
    if error.kind() == io::ErrorKind::NotFound {
        127
    } else {
        126
    }
}
