//! `SpdkAttachError::ExtendedReportUnsupported`: CTRATT bit 0 is clear, so SPDK would select
//! the short host-ID Report format. Attach refuses such a controller and detaches it before it allocates the
//! qpair or issues any Get Features or reservation command.
//!
//! Every history runs on its own test thread, so on its own scripted Native (`disk_tests::SCRIPT` is
//! thread-local), under its own address. A history scripts a controller as `attach_tests::script` does, every
//! fact valid, then sets the controller Identify data's CTRATT word and calls
//! `SpdkDisk::<Scripted>::configured` through `attach_tests::configure`. It records the answer, the native call
//! log and whether the address is still marked attached; a disk that did attach is then stopped and detached,
//! and only then is the record judged.
//!
//! - CTRATT 0, and CTRATT with every bit set but bit 0: the attach answers `ExtendedReportUnsupported`, the
//!   last native call is Detach, the log holds no AllocQpair, GetFeature, Register, Report or Acquire, and the
//!   address is no longer marked attached.
//! - Controls, the same script with bit 0 set (CTRATT 1, and CTRATT with every bit set): the attach succeeds,
//!   reads the host identifier and allocates the qpair, and the address stays marked attached until the
//!   detach.

use super::super::disk::{Disk, QuiesceStatus};
use super::super::identify_tests::SERIAL;
use super::attach_tests::{configure, script};
use super::disk::{SpdkAttachError, attached};
use super::disk_tests::{Call, SCRIPT, calls};
use crate::native::{Environment, registration_tests};

/// What one attach of a scripted controller showed.
#[derive(Debug)]
struct Attach {
    /// The refusal, or `Ok` for a disk that attached.
    answer: Result<(), SpdkAttachError>,
    /// The native call log when the attach returned.
    calls: Vec<Call>,
    /// Whether the address was marked attached before the attach and when it returned.
    marked: (bool, bool),
    /// For a disk that attached: whether its later detach succeeded and left the address unmarked.
    detached: Option<(bool, bool)>,
}

/// Attaches a scripted controller at `bdf` whose facts are all valid and whose CTRATT word is `ctratt`.
fn attach(bdf: &str, ctratt: u32) -> Attach {
    script(bdf, SERIAL, 9);
    SCRIPT.with_borrow_mut(|script| {
        script
            .controller
            .as_mut()
            .expect("premise: the script holds controller Identify data")
            .ctratt = spdk_sys::spdk_nvme_cdata_ctratt { raw: ctratt };
    });
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let before = attached().contains(bdf);
    let configured = configure(bdf, &mut registration);
    let log = calls();
    let after = attached().contains(bdf);
    let (answer, detached) = match configured {
        Err(refusal) => (Err(refusal), None),
        Ok(mut disk) => {
            let stops = (disk.quiesce(), disk.quiesce());
            assert_eq!(
                stops,
                (QuiesceStatus::Pending, QuiesceStatus::Stopped),
                "premise: an attached idle disk stops in two quiesce calls"
            );
            registration
                .device_stopped(
                    disk.stop_proof()
                        .expect("premise: a stopped disk gives its stop proof"),
                )
                .expect("premise: the registration takes the stop proof");
            let detached = disk
                .detach(&registration_tests::undone(registration))
                .is_ok();
            (Ok(()), Some((detached, attached().contains(bdf))))
        }
    };
    Attach {
        answer,
        calls: log,
        marked: (before, after),
        detached,
    }
}

/// The calls a refused controller must not have seen: the qpair allocation, Get Features and the
/// reservation commands.
const LATER: [Call; 5] = [
    Call::AllocQpair,
    Call::GetFeature,
    Call::Register,
    Call::Report,
    Call::Acquire,
];

fn later(log: &[Call]) -> Vec<Call> {
    LATER
        .into_iter()
        .filter(|call| log.contains(call))
        .collect()
}

/// Judges the attach of a controller whose CTRATT word `ctratt` has bit 0 clear.
fn refused(ctratt: u32, seen: &Attach) {
    assert_eq!(ctratt & 1, 0, "premise: CTRATT bit 0 is clear");
    assert!(
        seen.marked.0 && seen.calls.contains(&Call::ControllerData),
        "premise: the address was marked attached and the attach read the controller Identify data: \
         {seen:?}"
    );
    assert_eq!(
        seen.answer,
        Err(SpdkAttachError::ExtendedReportUnsupported),
        "attach refuses a controller whose CTRATT ({ctratt:#x}) has bit 0 clear: {seen:?}"
    );
    assert_eq!(
        seen.calls.last(),
        Some(&Call::Detach),
        "the refusal detaches the controller as its last native call: {seen:?}"
    );
    assert_eq!(
        later(&seen.calls),
        [],
        "the refusal comes before the qpair allocation, Get Features and every reservation \
         command: {seen:?}"
    );
    assert!(
        !seen.marked.1,
        "the refused controller's address is no longer marked attached: {seen:?}"
    );
}

#[unit_fixture]
/// Judges the control: the same script with CTRATT bit 0 set attaches.
fn attaches(ctratt: u32, seen: &Attach) {
    assert_eq!(ctratt & 1, 1, "premise: CTRATT bit 0 is set");
    assert_eq!(
        seen.answer,
        Ok(()),
        "the same controller with CTRATT ({ctratt:#x}) bit 0 set attaches: {seen:?}"
    );
    assert!(
        seen.calls.contains(&Call::GetFeature) && seen.calls.contains(&Call::AllocQpair),
        "an attach that succeeds reads the host identifier and allocates the qpair: {seen:?}"
    );
    assert!(
        !seen.calls.contains(&Call::Detach) && seen.marked == (true, true),
        "an attach that succeeds keeps the controller and its address: {seen:?}"
    );
    assert_eq!(
        seen.detached,
        Some((true, false)),
        "the attached disk detaches and frees its address: {seen:?}"
    );
}

#[test]
fn a_controller_with_no_ctratt_bit_is_refused_and_detached_before_qpair_and_commands() {
    let seen = attach("scripted:ctratt-zero", 0);
    refused(0, &seen);
}

#[test]
fn a_controller_with_every_ctratt_bit_but_bit_0_is_refused_and_detached_before_qpair_and_commands()
{
    let ctratt = !1;
    let seen = attach("scripted:ctratt-all-but-0", ctratt);
    refused(ctratt, &seen);
}

#[test]
fn the_same_controller_with_ctratt_bit_0_alone_attaches() {
    let seen = attach("scripted:ctratt-one", 1);
    attaches(1, &seen);
}

#[test]
fn the_same_controller_with_every_ctratt_bit_attaches() {
    let seen = attach("scripted:ctratt-all", u32::MAX);
    attaches(u32::MAX, &seen);
}
