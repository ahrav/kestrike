//! `kestrike-owner`, the owner process of one attached cache volume on a lab host.
//!
//! The binary refuses every invocation with exit status 2. A default build prints one line on standard error,
//! its refusal. A build under the lab cfg prints the lab line first, which says that the program is a lab build,
//! names the cfg and ends with two digests of the native patch set, the linked install's and the build's, and the
//! refusal behind it. The digests are constants of the build, which the kernel crate's `native` module states,
//! so the line is printed with no file read. Neither build reads an argument or a file, and neither opens a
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

use std::io::Write;
use std::process::ExitCode;

#[cfg(kestrike_lab)]
mod lab;
#[cfg(all(test, kestrike_lab))]
mod lab_tests;

/// The refusal's line: the one line a default build prints, and the line a build under the lab cfg prints behind
/// its lab line.
/// A lab build that answers `init` or `reset` prints no refusal.
const REFUSAL: &str = "kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store";

/// The first line a build under the lab cfg prints, ahead of every other act of the process, up to the pair that
/// ends it: the words that say the program is a lab build and name the cfg, one space and `patches=`. Behind
/// them the line holds two digests of the native patch set, the one the linked install's build record states
/// ahead of the one of the checkout the build read, as `lab::pair` writes them. `main` hands the line to
/// standard error whole, its line feed with it, in one write: a second writer of that stream lands ahead of
/// the line or behind it, and not between the words and the pair, where a reader cuts the line.
#[cfg(kestrike_lab)]
const LAB: &str = "kestrike-owner: lab build: this binary was compiled under the cfg kestrike_lab; it stays on the lab host that built it and is no release artifact patches=";

fn main() -> ExitCode {
    #[cfg(kestrike_lab)]
    let _ = std::io::stderr()
        .lock()
        .write_all(format!("{LAB}{}\n", lab::pair(kestrike::native::PATCHES)).as_bytes());
    #[cfg(kestrike_lab)]
    if let Some(status) = lab::invoked() {
        return status;
    }
    let _ = writeln!(std::io::stderr().lock(), "{REFUSAL}");
    ExitCode::from(2)
}
