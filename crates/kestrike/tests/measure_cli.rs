//! The built `kestrike-measure` names every word it enters in its one line, and enters each of its two readers by
//! that reader's own word.
//!
//! The cases start the program through `CARGO_BIN_EXE_kestrike-measure`, which Cargo gives where the feature
//! `measure` builds the binary, and the target's entry in `Cargo.toml` requires that feature. So a plain
//! `cargo test -p kestrike` and a plain `cargo test --workspace` neither build nor list this target, and
//! `cargo test -p kestrike --test measure_cli` ends with Cargo's line that the target requires the feature. No
//! lane and no hook builds a test under the feature, so a green check says nothing of these cases. They run by
//!
//! ```text
//! cargo test -p kestrike --features measure --test measure_cli
//! ```
//!
//! No start needs a device or a saved file. A start with no word and a start with `--help` enter nothing, and a
//! start with a reader's word ends at that reader's first line where the variable that names its file is unset.
//!
//! What the cases expect is written out here, as the program's operator reads it, and no case reads the
//! program's source for it: the line, in the program's order, which is the cell's words as its table states
//! them, then the reader of pairs, then the reader of acts; and each reader's word with its variable.
//!
//! This file supervises no process. Each case runs alone in a fresh process of this executable under
//! [`kept_threads::child`], which holds that process to [`WITHIN`], signals it through the process descriptor
//! of its creation alone and reaps it. That process starts the program through the standard library and waits
//! for its end there, which sends no signal. No process starts where `SIGCHLD` does not keep an exited child
//! for a wait: [`alone`] asks `waitable` of the tools crate's `tests/restart/sigchld.rs` ahead of each start.
//!
//! The supervisor ends the process of a case and nothing else. Where a case stalls because the program it
//! started does not end, that program is left running: it is a child of the case's process, and nothing
//! signals it or waits for it. The case's process says on its standard error which program it started and
//! under which process number, and that a stall of the case can leave it running, and the failure of a
//! stalled case holds those lines.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::io::Write;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

/// The read of the `SIGCHLD` action that the tools crate's bounded runner makes ahead of its starts.
#[path = "../../kestrike-tools/tests/restart/sigchld.rs"]
mod sigchld;

/// The line the program prints where it enters nothing.
const LINE: &str = "kestrike-measure: give one subcommand of measure, merge, owner, start, stop, fill, check, \
                    kinds-measure, kinds-owner, kinds-start, kinds-stop, kinds-prepare, siblings, siblings-acts";

/// The word of each reader and the variable an operator sets to name the file it reads: the reader of pairs,
/// then the reader of acts.
const READERS: [(&str, &str); 2] = [
    ("siblings", "KESTRIKE_SIBLINGS_PAIRS"),
    ("siblings-acts", "KESTRIKE_SIBLINGS_ACTS"),
];

/// The status the program ends a list and a reader's usage with, as the decision on the line and each reader's
/// usage text state it.
const LISTED: i32 = 2;

/// How long the process of one case may run, each of its starts of the program included. The admission of
/// `measure-host run` gives a measure's `--help` ten seconds and refuses one that runs past them, and a case
/// gives the whole of its run the same.
const WITHIN: Duration = Duration::from_secs(10);

/// Whether this process is the one that runs the case `id` alone, which then goes on to its starts. A process
/// that is not starts this executable again on that case, through [`kept_threads::child::enters`], and holds
/// the new process to one passed case within [`WITHIN`] of its spawn.
///
/// A process that a wait finds running behind the deadline gets `SIGKILL` through its process descriptor and
/// is reaped, and the failure says which of the two held: `stalled` for a process that was reaped, `left
/// unreaped behind its kill` for one that was not. Both speak of the case's process alone. A program that has
/// not ended by then is that process's child: nothing signals it, and it runs on. The failure holds what the
/// case's process wrote, the line of [`started`] that names the program and its process number among it.
///
/// # Panics
///
/// `alone` panics ahead of every start, in the starting process and in the case's own, where `SIGCHLD` is
/// ignored or carries `SA_NOCLDWAIT`: the kernel would reap an exited child itself, and no wait would read
/// its end. In the starting process it panics unless the case's process passes its one case within
/// [`WITHIN`], and the message holds that process's outcome and what it wrote.
fn alone(id: &str) -> bool {
    if let Err(reason) = sigchld::waitable() {
        panic!("{id} starts no process: {reason}");
    }
    kept_threads::child::enters(id, WITHIN)
}

/// The end of the built program started with `words` and no variable. Ahead of its wait for that end,
/// `started` writes on this process's standard error the program's path, `words`, the process number the
/// program runs under, and that a stall of the case can leave it running: the supervisor of [`alone`] ends this
/// process at its deadline and not the program.
///
/// # Panics
///
/// `started` panics where the program does not start, where that line is not written, and where the
/// program's streams or its end do not read. The message names `words` and the error. `started` sends no
/// signal on any of these roads.
fn started(words: &[&str]) -> Output {
    let built = env!("CARGO_BIN_EXE_kestrike-measure");
    let mut program = Command::new(built);
    program.env_clear().args(words).stdin(Stdio::null());
    program.stdout(Stdio::piped()).stderr(Stdio::piped());
    let running = program.spawn();
    let running = running
        .unwrap_or_else(|error| panic!("kestrike-measure {words:?} does not start: {error}"));
    let number = running.id();
    let said = writeln!(
        std::io::stderr().lock(),
        "{built} {words:?} runs as process {number}; a stall of this case can leave it running"
    );
    said.unwrap_or_else(|error| panic!("kestrike-measure {words:?} as process {number}: {error}"));
    let ended = running.wait_with_output();
    ended.unwrap_or_else(|error| {
        panic!("kestrike-measure {words:?}, started as process {number}, has no end that reads: {error}")
    })
}

/// Started with no word, and with `--help`, the built program writes nothing on standard output, the whole
/// [`LINE`] on standard error and exits 2, with no device.
///
/// The case rejects a program that lists the cell's words alone, which leaves out the two readers' words, one
/// that ends its list with another status, which `measure-host run` refuses, and one that does not end.
#[test]
fn the_built_program_with_no_word_lists_every_word_it_enters_on_standard_error_and_exits_2() {
    const ID: &str =
        "the_built_program_with_no_word_lists_every_word_it_enters_on_standard_error_and_exits_2";
    if !alone(ID) {
        return;
    }
    let listed = format!("{LINE}\n");
    for words in [&[][..], &["--help"]] {
        let ended = started(words);
        assert_eq!(ended.status.code(), Some(LISTED), "{words:?}: the status");
        let printed = String::from_utf8_lossy(&ended.stdout);
        assert_eq!(printed, "", "{words:?}: standard output");
        let said = String::from_utf8_lossy(&ended.stderr);
        assert_eq!(said, listed, "{words:?}: standard error");
    }
}

/// Started with a reader's word and that reader's variable unset, the built program ends in that reader: its
/// first line on standard error names the reader's own word and variable, it writes nothing on standard output
/// and exits 2, with no device and no file read.
///
/// The case rejects a program whose two readers' arms are exchanged: the word of one then ends at the first
/// line of the other. It rejects a reader that asks for a variable of another spelling than [`READERS`] states.
#[test]
fn the_built_program_enters_each_reader_by_that_reader_s_own_word() {
    const ID: &str = "the_built_program_enters_each_reader_by_that_reader_s_own_word";
    if !alone(ID) {
        return;
    }
    for (word, variable) in READERS {
        let ended = started(&[word]);
        let said = String::from_utf8_lossy(&ended.stderr);
        let first = said.lines().next().unwrap_or_default();
        let own = format!("{word}: {variable} is unset");
        assert_eq!(first, own, "{word}: the first line of {said:?}");
        assert_eq!(ended.status.code(), Some(LISTED), "{word}: the status");
        let printed = String::from_utf8_lossy(&ended.stdout);
        assert_eq!(printed, "", "{word}: standard output");
    }
}
