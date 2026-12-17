//! `kestrike-owner`, the owner process of one attached cache volume on a lab host.
//!
//! The binary refuses every invocation: it prints one line on standard error and exits with status 2. It reads no
//! argument and no file, and it opens no device, table or store. The serving composition of `kestrike::host`
//! stands behind the host gate and the standby gate, whose lab constructors compile under the lab cfg alone. No
//! manifest, Cargo configuration, workflow or unit file sets that cfg, so no shipped build of this binary is an
//! owner.
//!
//! Under the lab cfg the test build of this target holds the lab cases (`lab_tests`), which construct both gates
//! from the qualification of a verified assignment.

use std::io::Write;
use std::process::ExitCode;

#[cfg(all(test, kestrike_lab))]
mod lab_tests;

/// The one line a refusing build prints.
const REFUSAL: &str = "kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store";

fn main() -> ExitCode {
    let _ = writeln!(std::io::stderr().lock(), "{REFUSAL}");
    ExitCode::from(2)
}
