//! Release keeps its record until every recorded device is restored.
//!
//! The unlink runs only once every recorded device is restored. Every refusal and failure keeps the file, a
//! failed unlink included, except a directory open or sync failing after the unlink, which returns its error as
//! the `mappings` step with the file already removed.
//!
//! Each test binds the fixture's ENI alone, then runs `Binder::release` with one restore fault: the ENI's network
//! device never returns, the network batch fails under an unchanged device name, or the write that binds the ENI
//! back to `ena` is refused. The failed release must name its fault and leave the mappings file holding, byte for
//! byte, the record the bind wrote. A second release with nothing failing must return the ENI to `ena` and remove
//! the file. The control runs the same bind and one release with no fault.

use std::fs;

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{bind_eni, new_binder, observed};
use super::fixture::{ENI_BDF, FakeKernel, FakeMetadata, Fixture};
use super::mappings::Mappings;

const MTU_COMMAND: &str = "ip link set dev if6 mtu 9001";

/// The restore fault a release meets.
#[derive(Clone, Copy)]
enum Fault {
    /// Nothing fails.
    Nothing,
    /// The ENI's network device is gone and does not come back during the release.
    DeviceAway,
    /// The first command of the network batch fails once, and the device keeps its name.
    Batch,
    /// The kernel refuses the write that binds the ENI back to `ena`.
    DriverWrite,
}

/// What one release left behind.
#[derive(Debug, PartialEq, Eq)]
struct Left {
    /// How the release ended: `ok`, `network`, or `step <name>`.
    ended: String,
    /// Whether the mappings file exists, holds the bytes the bind wrote, and parses as a record.
    record: Option<(bool, bool)>,
    /// The ENI's driver and driver override.
    eni: (Option<String>, Option<String>),
}

fn ended(result: &Result<(), BindError>) -> String {
    match result {
        Ok(()) => "ok".into(),
        Err(BindError::Network(_)) => "network".into(),
        Err(BindError::Step { step, .. }) => format!("step {step}"),
        Err(other) => format!("other {other:?}"),
    }
}

#[unit_fixture]
fn left(fixture: &Fixture, result: &Result<(), BindError>, written: &[u8]) -> Left {
    let path = mappings_path(&fixture.state_dir());
    Left {
        ended: ended(result),
        record: fs::read(&path)
            .ok()
            .map(|bytes| (bytes == written, Mappings::read(&path).is_ok())),
        eni: observed(fixture, ENI_BDF),
    }
}

#[unit_fixture]
/// Binds the ENI alone, releases under `fault`, then releases again with nothing failing. Returns what the bind
/// recorded as a premise, what the first release left, and what the second left.
fn release_under(fault: Fault) -> (bool, Left, Left) {
    let fixture = Fixture::new(4096);
    let binder: Binder<FakeKernel> = new_binder(&fixture);
    let bound = bind_eni(&binder, None, &FakeMetadata::new());
    let path = mappings_path(&fixture.state_dir());
    let written = fs::read(&path).unwrap_or_default();
    let premise = bound.is_ok()
        && !written.is_empty()
        && observed(&fixture, ENI_BDF).0.as_deref() == Some("vfio-pci");

    let net = fixture.root.join("sys/class/net/ens6");
    let away = fixture.root.join("ens6-away");
    match fault {
        Fault::Nothing => {}
        Fault::DeviceAway => fs::rename(&net, &away).unwrap(),
        Fault::Batch => {
            binder
                .kernel
                .queued
                .borrow_mut()
                .insert(MTU_COMMAND.into(), [None].into());
        }
        Fault::DriverWrite => {
            binder.kernel.fail.replace(Some("ena/bind"));
        }
    }
    let first = binder.release(&[]);
    let first = left(&fixture, &first, &written);

    if matches!(fault, Fault::DeviceAway) {
        fs::rename(&away, &net).unwrap();
    }
    let second = binder.release(&[]);
    let second = left(&fixture, &second, &written);
    drop(binder);
    drop(fixture);
    (premise, first, second)
}

/// The record a failed release must leave: present, the bind's bytes, readable.
const KEPT: Option<(bool, bool)> = Some((true, true));

#[unit_fixture]
fn on_ena() -> (Option<String>, Option<String>) {
    (Some("ena".into()), None)
}

#[unit_fixture]
/// What the release after the failed one must leave: the ENI on `ena` and no record.
fn restored_and_removed() -> Left {
    Left {
        ended: "ok".into(),
        record: None,
        eni: on_ena(),
    }
}

#[test]
fn a_release_whose_eni_device_never_returns_keeps_the_record_for_a_retry() {
    let (premise, first, second) = release_under(Fault::DeviceAway);
    assert!(
        premise,
        "premise: the bind recorded the ENI and moved it to vfio-pci"
    );
    assert_eq!(first.ended, "network", "the lookup found no device");
    assert_eq!(
        first.record, KEPT,
        "a release whose ENI device did not return keeps the record the bind wrote"
    );
    assert_eq!(
        second,
        restored_and_removed(),
        "the retry restores the ENI and removes the record"
    );
}

#[test]
fn a_release_whose_network_batch_fails_keeps_the_record_for_a_retry() {
    let (premise, first, second) = release_under(Fault::Batch);
    assert!(
        premise,
        "premise: the bind recorded the ENI and moved it to vfio-pci"
    );
    assert_eq!(
        first.ended, "step network",
        "the batch failed under an unchanged name"
    );
    assert_eq!(
        first.record, KEPT,
        "a release whose network batch failed keeps the record the bind wrote"
    );
    assert_eq!(
        first.eni,
        on_ena(),
        "the driver restore ran before the batch"
    );
    assert_eq!(
        second,
        restored_and_removed(),
        "the retry restores the ENI and removes the record"
    );
}

#[test]
fn a_release_whose_driver_write_is_refused_keeps_the_record_for_a_retry() {
    let (premise, first, second) = release_under(Fault::DriverWrite);
    assert!(
        premise,
        "premise: the bind recorded the ENI and moved it to vfio-pci"
    );
    assert_eq!(first.ended, "step bind", "the bind to ena was refused");
    assert_eq!(
        first.record, KEPT,
        "a release whose driver write was refused keeps the record the bind wrote"
    );
    assert_eq!(first.eni.0, None, "the ENI is left on no driver");
    assert_eq!(
        second,
        restored_and_removed(),
        "the retry restores the ENI and removes the record"
    );
}

/// The control: the same bind and a release with no fault. The first release restores the ENI and removes the
/// record, and a second finds no record to read.
#[test]
fn a_release_with_nothing_failing_restores_the_eni_and_removes_the_record() {
    let (premise, first, second) = release_under(Fault::Nothing);
    assert!(
        premise,
        "premise: the bind recorded the ENI and moved it to vfio-pci"
    );
    assert_eq!(first, restored_and_removed());
    assert!(
        second.ended.starts_with("other Mappings"),
        "a release with no record refuses at the record: {}",
        second.ended
    );
    assert_eq!((second.record, second.eni), (None, on_ena()));
}
