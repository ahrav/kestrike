//! A bus fault reaches the native layer's handling only where a registered
//! error handler claims it, and the SIGBUS action is the native layer's only
//! behind the first registration.
//!
//! The environment library's SIGBUS object, `sigbus_handler.o` of
//! `libspdk_env_dpdk.a`, holds the handler and the two registration calls,
//! and the one caller that registers in this tree is the construction of an
//! NVMe PCIe controller, which needs a device. Each case here registers a
//! handler of its own instead: it builds the fixture `native/bus_fault.c`
//! with the host's `cc` against the build's checked copies of that archive
//! and of the log archive it calls, runs the fixture in one mode and reads
//! what the fixture wrote and how it ended. The link takes the two archives
//! plainly, so it pulls the SIGBUS object and the log's and no other member
//! of the native layer: the cases hold the object's handling, and the
//! load test of the C library holds what a load of the whole layer does.
//!
//! A fixture that takes a fault which repeats without end ends by its own
//! alarm after five seconds, which a case reads as another ending than the
//! one it expects.
//!
//! The cases need `cc` beside the native install and have no skip. They
//! link the install's archives without the sanitizer's runtime, whose own
//! SIGBUS handler would stand in the place of the default action, so the
//! crate compiles them for the ordinary install alone.

use std::env;
use std::format;
use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{self, Command};
use std::string::String;

use crate::metadata::checked_name;

/// The number of SIGBUS on Linux for AArch64 and x86-64, the two
/// architectures the build links for.
const SIGBUS: i32 = 7;

/// How a run of the fixture ended and what it wrote on standard output.
#[derive(Debug, PartialEq, Eq)]
struct Run {
    /// The exit code, where the fixture exited.
    code: Option<i32>,
    /// The signal's number, where a signal ended the fixture.
    signal: Option<i32>,
    written: String,
}

impl Run {
    /// A run that wrote `written` and exited 0.
    fn exited(written: &str) -> Self {
        Self {
            code: Some(0),
            signal: None,
            written: written.into(),
        }
    }

    /// A run that wrote `written` and ended by SIGBUS.
    fn ended_by_sigbus(written: &str) -> Self {
        Self {
            code: None,
            signal: Some(SIGBUS),
            written: written.into(),
        }
    }
}

/// Builds the fixture as a binary of this call's own, runs it with `mode`
/// as its one argument and returns how it ended.
///
/// # Panics
///
/// Panics where `cc` does not start or does not build the fixture, with
/// the compiler's words: an install made before the patch that adds
/// `spdk_pci_claim_error` fails the link here.
fn ran(mode: &str) -> Run {
    let out = Path::new(env!("OUT_DIR"));
    let binary = out.join(format!("bus-fault-{}-{mode}", process::id()));
    let archive = |name: &str| {
        out.join("archives")
            .join(format!("lib{}.a", checked_name(name)))
    };
    let built = Command::new("cc")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("native/bus_fault.c"))
        .arg("-o")
        .arg(&binary)
        .arg(archive("spdk_env_dpdk"))
        .arg(archive("spdk_log"))
        .output()
        .expect("cc starts");
    assert!(
        built.status.success(),
        "the fixture did not build: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let run = Command::new(&binary)
        .arg(mode)
        .output()
        .expect("the fixture starts");
    fs::remove_file(&binary).expect("the fixture's binary is removed");
    Run {
        code: run.status.code(),
        signal: run.status.signal(),
        written: String::from_utf8_lossy(&run.stdout).into_owned(),
    }
}

/// A program that links the SIGBUS object and registers no error handler
/// ends by SIGBUS on its own bus fault, as it does without the object: the
/// object sets no action at load. An object whose constructor sets the
/// handler returns from each such fault to the faulting read, and the
/// fixture then ends by its alarm.
#[test]
fn a_bus_fault_with_no_handler_registered_ends_the_program_by_sigbus() {
    assert_eq!(ran("bare"), Run::ended_by_sigbus(""));
}

/// Each fault that the registered handler repairs and claims returns into
/// the read, which reads the repaired page, and the second such fault finds
/// the native handler still set. A handler that gave SIGBUS back behind a
/// claimed fault would end the program at its second fault.
#[test]
fn a_fault_that_a_registered_handler_claims_returns_into_the_repaired_read() {
    let written = "claimed\nread 0\nclaimed\nread 0\n";
    assert_eq!(ran("claiming"), Run::exited(written));
}

/// A fault that the registered handler does not claim goes back to the
/// action the registration displaced, here the default one: the handler
/// runs once and the program ends by SIGBUS. A handler that returned from
/// the fault would call the registered handler again without end.
#[test]
fn a_fault_that_no_registered_handler_claims_ends_the_program_by_sigbus() {
    assert_eq!(ran("declining"), Run::ended_by_sigbus("declined\n"));
}

/// The action that an unclaimed fault goes back to is the one the program
/// had set ahead of the registration: the program's own handler runs behind
/// the registered one. A registration that saved no action would leave the
/// default one, and the program would end by SIGBUS.
#[test]
fn an_unclaimed_fault_runs_the_handler_the_program_set_ahead_of_the_registration() {
    assert_eq!(ran("displaced"), Run::exited("declined\nown\n"));
}

/// A claim holds for the one fault it was made in: behind a claimed fault,
/// a fault that the same handler declines ends the program by SIGBUS. A
/// claim that outlived its fault would return from the second one without
/// end.
#[test]
fn a_claim_does_not_outlive_the_fault_it_was_made_for() {
    let written = "claimed\nread 0\ndeclined\n";
    assert_eq!(ran("once"), Run::ended_by_sigbus(written));
}
