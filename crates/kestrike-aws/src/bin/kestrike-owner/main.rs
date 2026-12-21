//! `kestrike-owner`, the owner process of one attached cache volume on a lab host.
//!
//! The binary refuses every invocation with exit status 2. A default build prints one line on standard error,
//! its refusal. A build under the lab cfg prints the lab line first, which says that the program is a lab build
//! and names the cfg, and the refusal behind it. Neither build reads an argument or a file, and neither opens a
//! device, table or store. The serving composition of `kestrike::host` stands behind the host gate and the
//! standby gate, whose lab constructors compile under the lab cfg alone. No manifest, Cargo configuration,
//! workflow or unit file sets that cfg, so no shipped build of this binary is an owner. On 64-bit Linux, the one
//! target on which this package depends on the kernel crate, a build that receives the cfg from its environment
//! fails at that crate's lab guard, in the host gate's file, unless the environment also names the cfg's setter
//! in the guard's marker, a variable that a setter gives to its build's environment and to no compiler flags.
//!
//! Under the lab cfg the test build of this target holds the lab cases (`lab_tests`), which construct both gates
//! from the qualification of a verified assignment.
//! Under the lab cfg the binary also answers the two words of its lab module (`lab`), `init` and `reset`, behind
//! its lab line. The two construct no gate, serve no volume and open no device; each loads the configuration its
//! command line names and works on the files and the store records that the lab module's documentation lists.
//! A lab build reads its arguments to tell the two words from every other invocation. With that read apart,
//! what the first paragraph says of every invocation holds for each one whose first word is neither: a lab
//! build prints its lab line and the refusal and exits with status 2.
//! A lab build answers a third word, which the last two sentences count beside the two: an invocation whose
//! first word is `run` is told from every other as well and is not refused.
//! `run`, the word of its module `run`, runs one incarnation of an owner: it constructs both gates from the
//! qualification of the state directory's verified assignment and serves the volume of its mappings, behind the
//! bound claim of the mapped device entry. The mappings file's format holds no mark of the instance a bind
//! bound, so that claim is refused for an entry read from the file: a `run` ends there on every host, behind
//! its gates and ahead of the dataplane's first acquisition.
//! A lab build answers two further words, which the sentences above count beside the three: `supervise` and
//! `status`, the words of its module `supervise`. `supervise` is the owner's supervisor, the command of the unit
//! `kestrike-owner@.service`: a parent process that starts each incarnation of one volume's owner as its
//! child `run`, reads each end through the child's process descriptor and restarts behind every end, after a
//! backoff, until it is asked to stop. It constructs no gate, opens no device and holds no key. `status`
//! prints the newest start and the newest end of the supervisor's record.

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

/// The refusal's line: the one line a default build prints, and the line a build under the lab cfg prints behind
/// its lab line.
/// A lab build that answers `init` or `reset` prints no refusal.
const REFUSAL: &str = "kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store";

/// The first line a build under the lab cfg prints, ahead of every other act of the process.
#[cfg(kestrike_lab)]
const LAB: &str = "kestrike-owner: lab build: this binary was compiled under the cfg kestrike_lab; it stays on the lab host that built it and is no release artifact";

/// The status of the lab word that `words`, the process's words behind its name, open with: `init`, `reset`,
/// `run`, `supervise` or `status`. `None` where the first word is none of the five, which the binary refuses.
///
/// The three signals a write to a descriptor can be answered with are set ignored ahead of every word
/// (`ignore_write_signals`): `init` writes its provisioning files and `reset` its status line, each to a file
/// that can stand at its size limit, `run` its lines and `supervise` its record, so such a write fails as a
/// write and no signal ends a process that holds the owner lock or a child. Where a signal's action cannot
/// be set, no word is tried: the line that says so goes to standard error and the status is the lab module's
/// for a command that ended short.
#[cfg(kestrike_lab)]
fn answered(words: &[std::ffi::OsString]) -> Option<u8> {
    if let Err(error) = kestrike::native::ignore_write_signals() {
        let line = format!("kestrike-owner: the write signals: {error}");
        let _ = writeln!(std::io::stderr().lock(), "{line}");
        return Some(lab::FAILED);
    }
    lab::invoked(words)
        .or_else(|| run::invoked(words))
        .or_else(|| supervise::invoked(words))
}

fn main() -> ExitCode {
    #[cfg(kestrike_lab)]
    let _ = writeln!(std::io::stderr().lock(), "{LAB}");
    #[cfg(kestrike_lab)]
    if let Some(status) = answered(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        return ExitCode::from(status);
    }
    let _ = writeln!(std::io::stderr().lock(), "{REFUSAL}");
    ExitCode::from(2)
}
