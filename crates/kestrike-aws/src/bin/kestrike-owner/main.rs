//! `kestrike-owner`, the owner process of one attached cache volume on a lab host.
//!
//! A build without the lab cfg refuses every invocation: it prints one line on standard error and exits with
//! status 2. It reads no argument and no file, and it opens no device, table or store. The serving composition
//! of `kestrike::host` stands behind the host gate and the standby gate, whose lab constructors compile under
//! the lab cfg alone. No manifest, Cargo configuration, workflow or unit file sets that cfg, so no shipped build
//! of this binary is an owner.
//!
//! Under the lab cfg the test build of this target holds the lab cases (`lab_tests`), which construct both gates
//! from the qualification of a verified assignment, and the binary answers three words. `init` and `reset`, the
//! two words of its lab module (`lab`), construct no gate, serve no volume and open no device. `run`, the word
//! of its module `run`, runs one incarnation of an owner: it constructs both gates from the qualification of the
//! state directory's verified assignment and serves the volume of its mappings. The binary refuses every other
//! invocation with the same line and status.

use std::io::Write;
use std::process::ExitCode;

#[cfg(kestrike_lab)]
mod lab;
#[cfg(all(test, kestrike_lab))]
mod lab_tests;
#[cfg(kestrike_lab)]
mod run;

/// The one line a refusing build prints.
const REFUSAL: &str = "kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store";

fn main() -> ExitCode {
    #[cfg(kestrike_lab)]
    if let Some(status) = lab::invoked().or_else(run::invoked) {
        return status;
    }
    let _ = writeln!(std::io::stderr().lock(), "{REFUSAL}");
    ExitCode::from(2)
}
