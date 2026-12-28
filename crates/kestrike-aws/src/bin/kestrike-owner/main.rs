//! `kestrike-owner`, the owner process of one attached cache volume on a lab host.
//!
//! A default build refuses every invocation with exit status 2: it prints one line on standard error, its
//! refusal, reads no argument and no file, and opens no device, table or store. Ahead of the line it sets the
//! three signals a write can be answered with ignored, by the C library's call and with no item of the kernel
//! crate, so the status is 2 also where standard error refuses the write, as a file at its size limit does:
//! no complete line is owed there, the stream holds none of it or a prefix of it, and standard output stays
//! empty; where a signal's action cannot be set it writes nothing and exits 2. A pipe
//! that takes no write holds the process. A build under the lab cfg prints
//! the lab line first, which says that the program is a lab build, names the cfg and ends with two digests of the
//! native patch set, the linked install's and the build's. The digests are constants of the build, which the
//! kernel crate's `native` module states, so the line is printed with no file read. Ahead of the line a lab
//! build sets the three signals a write can be answered with ignored, so the line is its first output and,
//! where the three are set, no write of it ends or stops the process. The line is a notice to the
//! reader of standard error: where its write fails, the result is dropped and the build goes on as it would
//! behind a line that was written. A lab build then answers its arguments: it answers ten words, `init`,
//! `reset` and `format-set` of its lab module, `run` of its module `run`, `supervise` and `status` of its
//! module `supervise`, and `start`, `kill`, `supervised-restart` and `stop` of its module `exercise`, and
//! refuses every other invocation, one with no word and `format-set` with a further word behind it among
//! them,
//! with a refusal of its own behind its lab line, one line that names the ten words, and exit
//! status 2: the
//! default build's refusal says that the build constructs no host gate, and a lab build's `run` constructs
//! both gates. The serving composition of `kestrike::host` stands
//! behind the host gate and the standby gate, whose lab constructors compile under the lab cfg alone. No
//! manifest, Cargo configuration,
//! workflow or unit file sets that cfg, so no shipped build of this binary is an owner. On 64-bit Linux, the one
//! target on which this package depends on the kernel crate, a build that receives the cfg from its environment
//! fails at that crate's lab guard, in the host gate's file, unless the environment also names the cfg's setter
//! in the guard's marker, a variable that a setter gives to its build's environment and to no compiler flags.
//!
//! Under the lab cfg the test build of this target holds the lab cases (`lab_tests`), which construct both gates
//! from the qualification of a verified assignment, the cases of the word `run` and the cases of the words
//! `supervise` and `status` and of the exercise's four words (`supervise_tests`).
//! Under the lab cfg the binary also answers the three words of its lab module (`lab`), `init`, `reset` and
//! `format-set`, behind its lab line. The three construct no gate, serve no volume and open no device; `init` and
//! `reset` each load the configuration their command line names and work on the files and the store records that
//! the lab module's documentation lists, and `format-set` prints the format set the build declares, under the
//! SHA-256 of the regular file at `/proc/self/exe`, which on the kernel's own `/proc` is the file the kernel
//! started, the program's executable where the program is started by that executable's path, on standard
//! output and reads nothing else.
//! The fourth word, `run` of the module `run`, runs one incarnation of an owner. It judges its command line,
//! the configuration that line names, that configuration's key file and the values its start is planned from,
//! reads the mark of the boot under the state directory's owner lock, constructs both gates from the
//! qualification of the state directory's verified assignment, and serves the volume of its mappings through
//! the incarnation function, behind the bound claim of the mapped device entry. The mappings file's format
//! holds no mark of the instance a bind bound, so that claim is refused for an entry read from the file: no
//! `run` passes it on any host, and one that reaches it ends behind its gates and ahead of the dataplane's
//! first acquisition.
//! The fifth and the sixth word, `supervise` and `status`, are the module `supervise`. `supervise` is the
//! owner's supervisor, the command of the
//! unit `kestrike-owner@.service`: a parent process that starts each incarnation of one volume's owner as its
//! child `run`, takes that child's statuses from a status pipe and publishes them to the volume's status
//! cell, reads each end through the child's process descriptor and starts the next behind it, after a
//! backoff or, behind a planned end of a run of 50 s or longer, with no wait, until it is asked to stop or a child ends with a status that waits for an operator. It opens no
//! device. `status` reads the supervisor's record, prints its newest start with that start's latest phase,
//! its newest end and the lines that start's child left in it, and opens no device.
//! The last four words are the module `exercise`, the commands of the exercise on a lab host pair. `start`
//! runs the bind command its words give it, asks the supervisor's unit to start behind a bind that ended at
//! status 0, and ends once the supervisor's record shows its newest child serving and that child's process
//! runs. `kill` sends `SIGKILL`
//! to the record's newest child alone, through a descriptor held to the identity the record states of it.
//! `supervised-restart` starts nothing and prints, from the record, the times of the restart behind a
//! kill. `stop` asks the unit to stop and ends once it reads inactive. None of the four starts an owner.
//! The words themselves open no device and take no owner lock; `start` runs the bind command its caller
//! gives, which acts on what its own words name, and no word checks that those name the configuration's
//! volume or state directory; the child that `kill` ends holds its device.

use std::io::Write;
use std::process::ExitCode;

#[cfg(kestrike_lab)]
mod exercise;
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

/// The refusal's line: the one line a default build prints. A build under the lab cfg prints it at no command
/// line: `answered` gives a status for every one, and `main` returns that status ahead of the statement that
/// writes this line.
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

/// The lab build's refusal: the line a build under the lab cfg prints behind its lab line where its words open
/// with none of its ten lab words, a start with no word among them, or hold a word behind `format-set`. Its
/// text names the ten words. It stands in the place of `REFUSAL`,
/// whose words are untrue of a lab build: the word `run` of a lab build constructs both gates.
#[cfg(kestrike_lab)]
const UNANSWERED: &str = "kestrike-owner: refused: this lab build answers the words init, reset, format-set, run, supervise, status, start, kill, supervised-restart and stop, and this command line opens with none of them";

/// A lab build's answer to `words`, the process's words behind its name: the lab line, and behind it the status
/// of the lab word the words open with, `init`, `reset`, `format-set`, `run`, `supervise`, `status`, `start`,
/// `kill`, `supervised-restart` or `stop`. Where the
/// words open with none of the ten, are none, or hold a word behind `format-set`, the answer is the lab
/// build's refusal: the line `UNANSWERED` on
/// standard error behind the lab line, and the lab module's status for a refused command line. The answer is
/// `Some` for every `words`, so in a lab build `main` returns it and runs neither of the two statements behind
/// its read of it.
///
/// The three signals a write to a descriptor can be answered with are set ignored first, ahead of the lab line
/// and of all ten words (`ignore_write_signals`). `init` writes its provisioning files while it holds the
/// owner lock. `init` and `reset` write their lines behind the lock's release, and so does `run` its last
/// line, but for a run whose release was held, which keeps the lock to its end. Under the lock `run` writes
/// the lines its incarnation and its port hand to its two handoffs, whose drain threads write them, the one
/// line of a process it keeps, and the native environment its own log. `supervise` appends its record's lines and
/// replaces the open file while a child of its own runs. Each such write can meet a
/// file at its size limit, a pipe whose reader closed, or a terminal that
/// stops a background writer. With the three ignored, a write at the limit or to the closed pipe fails as a
/// write and one to the terminal goes through, the lab line's among them: none of the three signals ends or
/// stops `init` or `run` under the lock or `supervise` over its child, and a word's status stands behind a
/// line its stream refused, for `format-set` the status of a set that could not be written.
///
/// Where a signal's action cannot be set, the lab line is still written first and no word is tried: the line
/// that says so goes to standard error behind the lab line and the status is the lab module's for a command
/// that ended short. That end is the entry's and no end of a word, whatever the first word is: the lab
/// module's statuses, the table of `run`, the statuses of `supervise` and the exercise's hold none of it, and
/// their words for status 1, which follow an accepted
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
    let answer = match words.first().and_then(|word| word.to_str()) {
        Some("format-set") => lab::format_set(words.iter().skip(1).cloned(), || {
            kestrike::failover::rollout::print::word("kestrike-owner")
        }),
        _ => lab::invoked(words)
            .or_else(|| run::invoked(words))
            .or_else(|| supervise::invoked(words))
            .or_else(|| exercise::invoked(words)),
    };
    Some(answer.unwrap_or_else(|| {
        let _ = writeln!(std::io::stderr().lock(), "{UNANSWERED}");
        lab::REFUSED
    }))
}

fn main() -> ExitCode {
    #[cfg(kestrike_lab)]
    if let Some(status) = answered(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        return ExitCode::from(status);
    }
    #[cfg(not(kestrike_lab))]
    for signal in [libc::SIGXFSZ, libc::SIGPIPE, libc::SIGTTOU] {
        // SAFETY: `SIG_IGN` selects the kernel's ignore disposition, and the call changes the disposition of
        // `signal` alone.
        if unsafe { libc::signal(signal, libc::SIG_IGN) } == libc::SIG_ERR {
            return ExitCode::from(2);
        }
    }
    let _ = writeln!(std::io::stderr().lock(), "{REFUSAL}");
    ExitCode::from(2)
}
