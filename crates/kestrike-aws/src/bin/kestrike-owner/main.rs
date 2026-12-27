//! `kestrike-owner`, the owner process of one attached cache volume on a lab host.
//!
//! A default build refuses every invocation with exit status 2: it prints one line on standard error, its
//! refusal, reads no argument and no file, and opens no device, table or store. A build under the lab cfg prints
//! the lab line first, which says that the program is a lab build, names the cfg and ends with two digests of the
//! native patch set, the linked install's and the build's. The digests are constants of the build, which the
//! kernel crate's `native` module states, so the line is printed with no file read. Ahead of the line a lab
//! build sets the three signals a write can be answered with ignored, so the line is its first output and,
//! where the three are set, no write of it ends or stops the process. The line is a notice to the
//! reader of standard error: where its write fails, the result is dropped and the build goes on as it would
//! behind a line that was written. A lab build then answers its arguments: it answers five words, `init` and
//! `reset` of its lab module, `run` of its module `run` and `supervise` and `status` of its module
//! `supervise`, and refuses every other invocation
//! behind its lab line with exit status 2 and its own lines (`unanswered`): the first word of the command line as
//! given, or that none stands, and the command lines of the five words. The default build's refusal is no line of
//! a lab build. The serving composition of `kestrike::host` stands
//! behind the host gate and the standby gate, whose lab constructors compile under the lab cfg alone. No
//! manifest, Cargo configuration,
//! workflow or unit file sets that cfg, so no shipped build of this binary is an owner. On 64-bit Linux, the one
//! target on which this package depends on the kernel crate, a build that receives the cfg from its environment
//! fails at that crate's lab guard, in the host gate's file, unless the environment also names the cfg's setter
//! in the guard's marker, a variable that a setter gives to its build's environment and to no compiler flags.
//!
//! Under the lab cfg the test build of this target holds the lab cases (`lab_tests`), which construct both gates
//! from the qualification of a verified assignment, the cases of the word `run` and the cases of the words
//! `supervise` and `status` (`supervise_tests`).
//! Under the lab cfg the binary also answers the two words of its lab module (`lab`), `init` and `reset`, behind
//! its lab line. The two construct no gate, serve no volume and open no device; each loads the configuration its
//! command line names and works on the files and the store records that the lab module's documentation lists.
//! The third word, `run` of the module `run`, runs one incarnation of an owner. It judges its command line,
//! the configuration that line names, that configuration's key file and the values its start is planned from,
//! reads the mark of the boot under the state directory's owner lock, constructs both gates from the
//! qualification of the state directory's verified assignment, and serves the volume of its mappings through
//! the incarnation function, behind the bound claim of the mapped device entry. The mappings file's format
//! holds no mark of the instance a bind bound, so that claim is refused for an entry read from the file: no
//! `run` passes it on any host, and one that reaches it ends behind its gates and ahead of the dataplane's
//! first acquisition.
//! The last two words are the module `supervise`. `supervise` is the owner's supervisor, the command of the
//! unit `kestrike-owner@.service`: a parent process that starts each incarnation of one volume's owner as its
//! child `run`, reads each end through the child's process descriptor and starts the next behind it, after a
//! backoff, until it is asked to stop or a child ends with a status that waits for an operator. It opens no
//! device. `status` reads the supervisor's record, prints its newest start and its newest end, and opens no
//! device.

use std::io::Write;
use std::process::ExitCode;

#[cfg(kestrike_lab)]
mod lab;
#[cfg(all(test, kestrike_lab))]
mod lab_tests;
#[cfg(kestrike_lab)]
mod run;
#[cfg(kestrike_lab)]
mod supervise;
#[cfg(all(test, kestrike_lab))]
mod supervise_tests;

/// The refusal's line: the one line a default build prints. A lab build prints it for no command line: it
/// answers its five words, and words that open with none of them with its own lines (`unanswered`), since a
/// lab build's `run` does construct the two gates.
const REFUSAL: &str = "kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store";

/// The first line a build under the lab cfg prints, up to the pair that ends it: the words that say the program
/// is a lab build and name the cfg, one space and `patches=`. Behind them the line holds two digests of the
/// native patch set, the one the linked install's build record states ahead of the one of the checkout the
/// build read, as `lab::pair` writes them. Two acts of the process stand ahead of the line, the collection of
/// its words and the setting of the write signals, and neither reads or writes a file. `answered` hands the
/// line over in one buffer, its line feed with it, and one `write_all`, so a stream that takes that write whole
/// shows no other writer's bytes inside the line.
#[cfg(kestrike_lab)]
const LAB: &str = "kestrike-owner: lab build: this binary was compiled under the cfg kestrike_lab; it stays on the lab host that built it and is no release artifact patches=";

/// A lab build's answer to `words`, the process's words behind its name: the lab line, and behind it the status
/// of the lab word the words open with, `init`, `reset`, `run`, `supervise` or `status`. Where the first word
/// is none of the five, or no word stands, the answer is the status of a refusal behind the lines of
/// [`unanswered`]. Every command line has an answer, so the value is `Some` for each: the entry takes it through
/// an `if let`, behind which the default build's two statements stand as a build without the lab cfg compiles
/// them, and a lab build reaches those two for no command line.
///
/// The three signals a write to a descriptor can be answered with are set ignored first, ahead of the lab line
/// and of all five words (`ignore_write_signals`). `init` writes its provisioning files while it holds the
/// owner lock. `init` and `reset` write their lines behind the lock's release, and so does `run` its last
/// line, but for a run whose release was held, which keeps the lock to its end. Under the lock `run` writes
/// the lines its incarnation and its port hand to its two handoffs, whose drain threads write them, the one
/// line of a process it keeps, and the native environment its own log. `supervise` appends its record's lines and
/// replaces the open file while a child of its own runs. Each such write can meet a
/// file at its size limit, a pipe whose reader closed, or a terminal that
/// stops a background writer. With the three ignored, a write at the limit or to the closed pipe fails as a
/// write and one to the terminal goes through, the lab line's among them: none of the three signals ends or
/// stops `init` or `run` under the lock or `supervise` over its child, and a word's status stands behind a
/// line its stream refused.
///
/// Where a signal's action cannot be set, the lab line is still written first and no word is tried: the line
/// that says so goes to standard error behind the lab line and the status is the lab module's for a command
/// that ended short. That end is the entry's and no end of a word, whatever the first word is: the lab
/// module's statuses, the table of `run` and the statuses of `supervise` hold none of it, and their words for
/// status 1, which follow an accepted
/// configuration, do not describe it. Its two lines are written with at least one of the three signals at the
/// action the process started with, so a write that such a signal answers can still end or stop the process
/// there, with no lock held.
#[cfg(kestrike_lab)]
fn answered(words: &[std::ffi::OsString]) -> Option<u8> {
    let signals = kestrike::native::ignore_write_signals();
    let _ = std::io::stderr()
        .lock()
        .write_all(format!("{LAB}{}\n", lab::pair(kestrike::native::PATCHES)).as_bytes());
    if let Err(error) = signals {
        let line = format!("kestrike-owner: the write signals: {error}");
        let _ = writeln!(std::io::stderr().lock(), "{line}");
        return Some(lab::FAILED);
    }
    lab::invoked(words)
        .or_else(|| run::invoked(words))
        .or_else(|| supervise::invoked(words))
        .or_else(|| {
            let _ = std::io::stderr()
                .lock()
                .write_all(unanswered(words).as_bytes());
            Some(lab::REFUSED)
        })
}

/// The lines a lab build prints, behind its lab line, for words that open with none of its five: the first
/// word in Rust's debug form, which writes a control character of it as an escape, or the statement that no
/// word stands, and under it the command lines the build answers. Those are the three modules' own usage
/// texts, of `run`'s the first line, which is its command line, so the lines name each word a module answers
/// and no other. The lines state nothing about a gate: a mistyped word is a fault of the command line, and the
/// build it was given to is one whose `run` constructs both gates.
#[cfg(kestrike_lab)]
fn unanswered(words: &[std::ffi::OsString]) -> String {
    let first = match words.first() {
        Some(word) => format!("{word:?} is no word of a lab build"),
        None => "the command line holds no word".to_owned(),
    };
    let run = run::usage();
    let run = run.lines().next().unwrap_or_default();
    format!(
        "kestrike-owner: refused: {first}; a lab build answers:\n{}\n{run}\n{}\n",
        lab::USAGE,
        supervise::USAGE
    )
}

fn main() -> ExitCode {
    #[cfg(kestrike_lab)]
    if let Some(status) = answered(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        return ExitCode::from(status);
    }
    let _ = writeln!(std::io::stderr().lock(), "{REFUSAL}");
    ExitCode::from(2)
}
