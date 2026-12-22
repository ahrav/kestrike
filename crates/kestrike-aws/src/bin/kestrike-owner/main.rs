//! `kestrike-owner`, the owner process of one attached cache volume on a lab host.
//!
//! Under the lab cfg the test build of this target holds the lab cases (`lab_tests`), which construct both gates
//! from the qualification of a verified assignment.
//! Under the lab cfg the binary also answers the two words of its lab module (`lab`), `init` and `reset`, behind
//! its lab line. The two construct no gate, serve no volume and open no device; each loads the configuration its
//! command line names and works on the files and the store records that the lab module's documentation lists.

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

/// The first line a build under the lab cfg prints, ahead of every other act of the process.
#[cfg(kestrike_lab)]
const LAB: &str = "kestrike-owner: lab build: this binary was compiled under the cfg kestrike_lab; it stays on the lab host that built it and is no release artifact";

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
const REVISION: Option<&str> = kestrike::version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));

fn main() -> ExitCode {
    #[cfg(kestrike_lab)]
    let _ = writeln!(std::io::stderr().lock(), "{LAB}");
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    {
        let words: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        if kestrike::version::asked(&words) {
            let status = kestrike::version::answer("kestrike-owner", REVISION, &[]);
            return ExitCode::from(status);
        }
    }
    #[cfg(kestrike_lab)]
    if let Some(status) = lab::invoked() {
        return status;
    }
    let _ = writeln!(std::io::stderr().lock(), "{REFUSAL}");
    ExitCode::from(2)
}
