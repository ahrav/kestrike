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
//! Under the lab cfg the binary also answers the three words of its lab module (`lab`), `init`, `reset` and
//! `build`, behind its lab line. The three construct no gate, serve no volume and open no device; `init` and
//! `reset` each load the configuration their command line names and work on the files and the store records that
//! the lab module's documentation lists, and `build` prints the build's own print, the SHA-256 of the program's
//! executable and the format set the build declares, on standard output and reads nothing else.
//! A lab build reads its arguments to tell the three words from every other invocation. With that read apart,
//! what the first paragraph says of every invocation holds for each one whose first word is none of them, and for
//! `build` with a word behind it: a lab build prints its lab line and the refusal and exits with status 2.

use std::io::Write;
use std::process::ExitCode;

#[cfg(kestrike_lab)]
mod lab;
#[cfg(all(test, kestrike_lab))]
mod lab_tests;

/// The refusal's line: the one line a default build prints, and the line a build under the lab cfg prints behind
/// its lab line.
/// A lab build that answers `init`, `reset` or `build` prints no refusal.
const REFUSAL: &str = "kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store";

/// The first line a build under the lab cfg prints, ahead of every other act of the process.
#[cfg(kestrike_lab)]
const LAB: &str = "kestrike-owner: lab build: this binary was compiled under the cfg kestrike_lab; it stays on the lab host that built it and is no release artifact";

fn main() -> ExitCode {
    #[cfg(kestrike_lab)]
    let _ = writeln!(std::io::stderr().lock(), "{LAB}");
    #[cfg(kestrike_lab)]
    {
        let mut words = std::env::args_os().skip(1);
        let answered = match words.next().as_deref().and_then(std::ffi::OsStr::to_str) {
            Some("build") => {
                lab::build(words, kestrike::failover::rollout::print::word).map(ExitCode::from)
            }
            _ => lab::invoked(),
        };
        if let Some(status) = answered {
            return status;
        }
    }
    let _ = writeln!(std::io::stderr().lock(), "{REFUSAL}");
    ExitCode::from(2)
}
