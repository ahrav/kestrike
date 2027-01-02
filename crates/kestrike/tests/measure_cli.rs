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
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::io::Read;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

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

/// How long a start may run. The admission of `measure-host run` gives a measure's `--help` ten seconds and
/// refuses one that runs past them, and the cases give each other start the same.
const WITHIN: Duration = Duration::from_secs(10);

/// The end of the built program started with `words` and no variable, read within [`WITHIN`] of its start.
///
/// # Panics
///
/// `started` panics where, at the deadline, the program has not ended or one of its two streams is still
/// open, and where a stream or the program's end does not read. It kills the program and reaps it first, and
/// the message names `words`.
#[expect(
    clippy::disallowed_methods,
    reason = "the wait for the built program's process, which runs on the host and outside the simulation, is bounded with host time, and a thread of the host reads each of its streams"
)]
fn started(words: &[&str]) -> Output {
    let mut program = Command::new(env!("CARGO_BIN_EXE_kestrike-measure"));
    program.env_clear().args(words).stdin(Stdio::null());
    program.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = program.spawn().expect("kestrike-measure starts");
    let end = Instant::now() + WITHIN;
    let stopped = |child: &mut Child, why: &str| -> ! {
        let killed = child.kill().and_then(|()| child.wait());
        panic!("kestrike-measure {words:?} {why} and was killed: {killed:?}")
    };
    let past = format!("ran past {WITHIN:?}");
    let (sender, streams) = mpsc::channel();
    let read = |at: usize, stream: Option<Box<dyn Read + Send>>| {
        let (sender, mut stream) = (sender.clone(), stream.expect("a pipe of the program"));
        thread::spawn(move || {
            let mut all = Vec::new();
            let whole = stream.read_to_end(&mut all).map(|_| all);
            let _ = sender.send((at, whole));
        });
    };
    read(0, child.stdout.take().map(|out| Box::new(out) as _));
    read(1, child.stderr.take().map(|err| Box::new(err) as _));
    let mut written = [Vec::new(), Vec::new()];
    for _ in 0..written.len() {
        let left = end.saturating_duration_since(Instant::now());
        match streams.recv_timeout(left) {
            Ok((at, Ok(whole))) => written[at] = whole,
            Ok((_, Err(error))) => stopped(
                &mut child,
                &format!("gave a stream that does not read: {error}"),
            ),
            Err(_) => stopped(&mut child, &past),
        }
    }
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < end => thread::sleep(Duration::from_millis(5)),
            Ok(None) => stopped(&mut child, &past),
            Err(error) => stopped(
                &mut child,
                &format!("has an end that does not read: {error}"),
            ),
        }
    };
    let [stdout, stderr] = written;
    Output {
        status,
        stdout,
        stderr,
    }
}

/// Started with no word, and with `--help`, the built program writes nothing on standard output, the whole
/// [`LINE`] on standard error and exits 2, with no device.
///
/// The case rejects a program that lists the cell's words alone, which leaves out the two readers' words, one
/// that ends its list with another status, which `measure-host run` refuses, and one that does not end.
#[test]
fn the_built_program_with_no_word_lists_every_word_it_enters_on_standard_error_and_exits_2() {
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
