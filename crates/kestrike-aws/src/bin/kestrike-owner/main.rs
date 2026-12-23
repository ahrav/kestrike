//! `kestrike-owner`, the owner process of one attached cache volume on a lab host.
//!
//! A default build refuses every invocation with exit status 2: it prints one line on standard error, its
//! refusal, reads no argument and no file, and opens no device, table or store. A build under the lab cfg prints
//! the lab line first, which says that the program is a lab build, names the cfg and ends with two digests of the
//! native patch set, the linked install's and the build's. The digests are constants of the build, which the
//! kernel crate's `native` module states, so the line is printed with no file read. A lab build then reads its
//! arguments: it answers `init`, `reset` and `build`, the three words of its lab module, and refuses every other
//! invocation, `build` with a further word behind it among them,
//! with the refusal behind its lab line and exit status 2. The serving composition of `kestrike::host` stands
//! behind the host gate and the standby gate, whose lab constructors compile under the lab cfg alone. No
//! manifest, Cargo configuration,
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

/// The first line a build under the lab cfg prints, up to the pair that ends it: the words that say the program
/// is a lab build and name the cfg, one space and `patches=`. Behind them the line holds two digests of the
/// native patch set, the one the linked install's build record states ahead of the one of the checkout the
/// build read, as `lab::pair` writes them. The line is the first line of standard error and the first write of
/// the process, ahead of every argument, file, table, store and device, behind one statement that changes a
/// signal's disposition and reads and writes nothing: `main` first takes the file size limit's signal as a
/// write's error, so with standard error at that limit the line's write fails as it fails on a closed stream,
/// and no signal ends the start. `main` hands the line over in one buffer, its line feed with it, and one
/// `write_all`, so a stream that takes that write whole shows no other writer's bytes inside the line.
#[cfg(kestrike_lab)]
const LAB: &str = "kestrike-owner: lab build: this binary was compiled under the cfg kestrike_lab; it stays on the lab host that built it and is no release artifact patches=";

fn main() -> ExitCode {
    #[cfg(kestrike_lab)]
    let _ = kestrike::soak::limits_as_errors();
    #[cfg(kestrike_lab)]
    let _ = std::io::stderr()
        .lock()
        .write_all(format!("{LAB}{}\n", lab::pair(kestrike::native::PATCHES)).as_bytes());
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
