//! A bus fault reaches the native layer's handling only where a registered
//! error handler claims it, and an unclaimed one goes back to the action
//! that the first registration displaced.
//!
//! The environment library's SIGBUS object, `sigbus_handler.o` of
//! `libspdk_env_dpdk.a`, holds the handler and the two registration calls.
//! The one caller that registers in the build this crate links is the
//! construction of an NVMe PCIe controller, which needs a device, so each
//! case here registers a handler of its own instead: it builds the fixture
//! `native/bus_fault.c` with the host's `cc` against the build's checked
//! copies of that archive and of the log archive it calls, runs the fixture
//! in one mode and reads what the fixture wrote and how it ended. The link
//! takes the two archives plainly, so it pulls the SIGBUS object and the
//! log's and no other member of the native layer: the cases hold the
//! object's handling, and the load test of the C library holds what a load
//! of the whole layer does.
//!
//! The object sets its SIGBUS action under DPDK's memory lock for read.
//! The fixture links no DPDK and stands in for the two lock calls, and its
//! unlock writes `locked` where the action changed between the two. That
//! line opens what each mode writes, once: the first registration set the
//! action under the lock, and a second registration set none.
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
use std::process::Command;
use std::string::String;

use crate::generators_tests::scratch;
use crate::metadata::checked_name;

/// The number of SIGBUS on Linux for AArch64 and x86-64, the two
/// architectures the build links for.
const SIGBUS: i32 = 7;

/// How a run of the fixture ended: its exit code, or the number of the
/// signal that ended it, and what it wrote on standard output and on
/// standard error.
type Ended = (Option<i32>, Option<i32>, String, String);

/// Builds the fixture in a directory of this call's own, runs it with
/// `mode` as its one argument and returns how it ended.
///
/// # Panics
///
/// Panics where `cc` does not start or does not build the fixture, with
/// the compiler's words: an install made before the patch that adds
/// `spdk_pci_claim_error` fails the link here.
fn ran(mode: &str) -> Ended {
    let out = Path::new(env!("OUT_DIR"));
    let own = scratch("bus-fault");
    let binary = own.join("bus-fault");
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
    fs::remove_dir_all(&own).expect("the fixture's directory is removed");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (
        run.status.code(),
        run.status.signal(),
        text(&run.stdout),
        text(&run.stderr),
    )
}

/// A fault that the registered handler does not claim goes back to the
/// action the registration displaced, here the default one: the handler
/// runs once and the program ends by SIGBUS. A signal handler that returned
/// from the fault would bring it back to the registered handler, and the
/// fixture would exit 3.
#[test]
fn a_fault_that_no_registered_handler_claims_ends_the_program_by_sigbus() {
    let written = "locked\ndeclined\n".into();
    assert_eq!(
        ran("declining"),
        (None, Some(SIGBUS), written, String::new())
    );
}

/// The action that an unclaimed fault goes back to is the one the program
/// had set ahead of the first registration: the program's own handler runs
/// behind the registered one. A registration that saved no action would
/// leave the default one, and the program would end by SIGBUS. The fixture
/// registers two handlers here, and the second registration saves nothing:
/// one that saved the action it found, the native handler, would bring the
/// fault back to the registered handler.
#[test]
fn an_unclaimed_fault_runs_the_handler_the_program_set_ahead_of_the_first_registration() {
    let written = "locked\ndeclined\nown\n".into();
    assert_eq!(ran("displaced"), (Some(0), None, written, String::new()));
}

/// A fault that the registered handler repairs and claims returns into the
/// read, which reads the repaired page, and the native handler still
/// stands at the next fault. The claim holds for that one fault: the next,
/// which the same handler declines, ends the program by SIGBUS. A signal
/// handler that gave SIGBUS back behind every fault would end the program
/// at the second with no call of the registered handler, and a claim that
/// outlived its fault would bring the second back to it.
#[test]
fn a_claimed_fault_returns_into_the_repaired_read_and_the_claim_ends_with_it() {
    let written = "locked\nclaimed\nread 0\ndeclined\n".into();
    assert_eq!(ran("once"), (None, Some(SIGBUS), written, String::new()));
}
