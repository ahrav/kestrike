//! Release refuses a recorded address whose PCI identity changed, or that
//! holds no device.
//!
//! A recorded address holds its recorded device only while its PCI vendor
//! and device IDs are the ones the host expects there: the binder's
//! controller identity for the NVMe controller, an ENA identity for the
//! ENI. When they are not, `release` returns `NotRecorded`, its kernel sees
//! no write and no command, the mappings file remains and the device stays
//! on `vfio-pci`. An address with no device reads no IDs and refuses the
//! same way.
//!
//! For the controller the tests write the record themselves and move the
//! controller to `vfio-pci` with the three driver writes a bind makes, so
//! no process walk runs. For the ENI an ENI-only bind writes the record.
//! Then one fault: the device's PCI device ID changes, or the controller
//! leaves its address. The tests without
//! the fault run the same steps: release restores the device to its
//! original driver and removes the file.
//!
//! Each test computes what it saw into plain values, drops its fixtures,
//! and asserts last.

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{bind_eni, new_binder, observed};
use super::expected_identity_tests::recorded_on_vfio;
use super::fixture::{BDF, ENI_BDF, FakeKernel, FakeMetadata, Fixture};
use super::identity::ControllerIdentity;

/// A PCI device ID neither the EBS controller nor an ENA device carries.
const CHANGED_DEVICE: u16 = 0x0011;

/// How one release ended, as a value that outlives the fixtures.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Released,
    NotRecorded,
    Other(String),
}

/// What one release showed: how it ended, the driver writes and the commands its fake kernel saw,
/// whether the mappings file is still there, and the device's driver afterwards.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    ended: Ended,
    writes: Vec<(String, String)>,
    commands: Vec<String>,
    recorded: bool,
    driver: Option<String>,
}

/// The refusal the property requires: `NotRecorded`, nothing written, nothing run, the record kept and
/// the device still on `vfio-pci`.
fn refused_and_kept() -> Seen {
    Seen {
        ended: Ended::NotRecorded,
        writes: Vec::new(),
        commands: Vec::new(),
        recorded: true,
        driver: Some("vfio-pci".to_owned()),
    }
}

/// Releases through `binder`, whose kernel logs the caller emptied, and looks at device `bdf`.
fn release_and_look(fixture: &Fixture, binder: &Binder<FakeKernel>, bdf: &str) -> Seen {
    let ended = match binder.release(&[]) {
        Ok(()) => Ended::Released,
        Err(BindError::NotRecorded(_)) => Ended::NotRecorded,
        Err(other) => Ended::Other(format!("{other:?}")),
    };
    Seen {
        ended,
        writes: binder.kernel.writes.borrow().clone(),
        commands: binder.kernel.runs.borrow().clone(),
        recorded: mappings_path(&fixture.state_dir()).exists(),
        driver: observed(fixture, bdf).0,
    }
}

/// The premises about a recorded device, each checked before the verdict.
#[derive(Debug, PartialEq, Eq)]
struct Premises {
    /// The record was written, or why not.
    recorded: Result<(), String>,
    /// The device's driver once the record is written.
    driver: Option<String>,
    /// The device's PCI vendor and device IDs when release runs.
    pci: Option<(u16, u16)>,
}

/// Records the fixture's controller on `vfio-pci`, applies `fault` to the fixture, and releases through
/// a binder whose host expects the EBS identity.
fn controller_release(fault: impl FnOnce(&Fixture)) -> (Premises, Seen) {
    let fixture = Fixture::new(4096);
    let recorded = recorded_on_vfio(&fixture, ControllerIdentity::EBS).map(drop);
    let driver = observed(&fixture, BDF).0;
    fault(&fixture);
    let pci = fixture.host.pci_id(BDF);
    let binder = new_binder(&fixture);
    let seen = release_and_look(&fixture, &binder, BDF);
    drop(binder);
    drop(fixture);
    (
        Premises {
            recorded,
            driver,
            pci,
        },
        seen,
    )
}

/// Binds the fixture's ENI alone, applies `fault` to the fixture, and releases through the same binder
/// with its kernel's logs emptied.
fn eni_release(fault: impl FnOnce(&Fixture)) -> (Premises, Option<(u16, u16)>, Seen) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let before = fixture.host.pci_id(ENI_BDF);
    let recorded = bind_eni(&binder, None, &FakeMetadata::new())
        .map(drop)
        .map_err(|error| format!("{error:?}"));
    let driver = observed(&fixture, ENI_BDF).0;
    fault(&fixture);
    let pci = fixture.host.pci_id(ENI_BDF);
    binder.kernel.writes.borrow_mut().clear();
    binder.kernel.runs.borrow_mut().clear();
    let seen = release_and_look(&fixture, &binder, ENI_BDF);
    drop(binder);
    drop(fixture);
    (
        Premises {
            recorded,
            driver,
            pci,
        },
        before,
        seen,
    )
}

fn change_device_id(fixture: &Fixture, bdf: &str) {
    fixture.file(
        &format!("sys/bus/pci/devices/{bdf}/device"),
        &format!("{CHANGED_DEVICE:#06x}\n"),
    );
}

fn on_vfio_with(pci: (u16, u16)) -> Premises {
    Premises {
        recorded: Ok(()),
        driver: Some("vfio-pci".to_owned()),
        pci: Some(pci),
    }
}

/// The controller's PCI device ID changes after the record is written: the address no longer holds the
/// recorded device, so release refuses `NotRecorded`, writes and runs nothing, and keeps the record.
#[test]
fn release_refuses_a_recorded_controller_whose_pci_device_id_changed() {
    let (premises, seen) = controller_release(|fixture| change_device_id(fixture, BDF));

    assert_eq!(
        premises,
        on_vfio_with((ControllerIdentity::EBS.pci.0, CHANGED_DEVICE)),
        "premise: the controller is recorded, on vfio-pci, and now reads the changed device ID"
    );
    assert_eq!(
        seen,
        refused_and_kept(),
        "release refuses NotRecorded, writes nothing and keeps the record when a recorded address no longer holds the PCI identity the host expects"
    );
}

/// The controller leaves its recorded address after the record of the running boot is written: the
/// address holds no device and reads no PCI identity, so release refuses `NotRecorded`, writes and runs
/// nothing, and keeps the record byte for byte. An implementation that clears or restores on an empty
/// address fails the verdict, and one that empties the record it keeps fails the comparison of its bytes.
#[test]
fn release_refuses_a_recorded_controller_whose_address_holds_no_device() {
    let fixture = Fixture::new(4096);
    let written = recorded_on_vfio(&fixture, ControllerIdentity::EBS)
        .expect("premise: the controller's record, with the controller on vfio-pci");
    let driver = observed(&fixture, BDF).0;
    let (at, away) = (fixture.host.pci(BDF), fixture.host.pci("0000:00:1e.0"));
    std::fs::rename(at, away).expect("premise: the controller leaves its address");
    assert_eq!(
        (driver.as_deref(), fixture.host.pci_id(BDF)),
        (Some("vfio-pci"), None),
        "premise: the controller is recorded on vfio-pci, and its address now reads no PCI identity"
    );

    let binder = new_binder(&fixture);
    let seen = release_and_look(&fixture, &binder, BDF);
    assert_eq!(
        seen,
        Seen {
            driver: None,
            ..refused_and_kept()
        },
        "release refuses NotRecorded, writes nothing and keeps the record when a recorded address holds no device"
    );
    assert_eq!(
        std::fs::read(mappings_path(&fixture.state_dir())).ok(),
        Some(written),
        "the kept record holds the bytes it held ahead of the refusal"
    );
}

/// The counterpart of the controller refusal: the same record and move, no fault. Release restores the
/// controller to `nvme` and removes the file.
#[test]
fn release_restores_a_recorded_controller_that_holds_the_expected_identity() {
    let (premises, seen) = controller_release(|_| {});

    assert_eq!(
        premises,
        on_vfio_with(ControllerIdentity::EBS.pci),
        "premise: the controller is recorded, on vfio-pci, and keeps its EBS PCI identity"
    );
    assert_eq!(
        (seen.ended, seen.recorded, seen.driver.as_deref()),
        (Ended::Released, false, Some("nvme")),
        "with the identity as recorded, release restores the controller to nvme and removes the record"
    );
    assert!(
        !seen.writes.is_empty(),
        "the restoring release writes the controller's driver files"
    );
}

/// The same for an ENI-only bind: the ENI's PCI device ID changes before release, so its address no
/// longer holds an ENA device, and release refuses `NotRecorded`, writes and runs nothing, and keeps the
/// record.
#[test]
fn release_refuses_a_recorded_eni_whose_pci_device_id_changed() {
    let (premises, before, seen) = eni_release(|fixture| change_device_id(fixture, ENI_BDF));

    let vendor = before.map(|(vendor, _)| vendor);
    assert!(
        before.is_some_and(|(_, device)| device != CHANGED_DEVICE),
        "premise: the ENI's device ID before the bind is readable and is not the changed one: {before:?}"
    );
    assert_eq!(
        premises,
        Premises {
            recorded: Ok(()),
            driver: Some("vfio-pci".to_owned()),
            pci: vendor.map(|vendor| (vendor, CHANGED_DEVICE)),
        },
        "premise: the ENI-only bind succeeded, the ENI is on vfio-pci, and it now reads the changed device ID"
    );
    assert_eq!(
        seen,
        refused_and_kept(),
        "release refuses NotRecorded, writes nothing and keeps the record when the recorded ENI address no longer holds an ENA device"
    );
}

/// The counterpart of the ENI refusal: the same bind, no fault. Release restores the ENI to `ena` and removes
/// the file.
#[test]
fn release_restores_a_recorded_eni_that_holds_its_identity() {
    let (premises, before, seen) = eni_release(|_| {});

    assert_eq!(
        premises,
        Premises {
            recorded: Ok(()),
            driver: Some("vfio-pci".to_owned()),
            pci: before,
        },
        "premise: the ENI-only bind succeeded, the ENI is on vfio-pci, and its PCI identity is unchanged"
    );
    assert!(
        before.is_some(),
        "premise: the ENI's PCI identity is readable"
    );
    assert_eq!(
        (seen.ended, seen.recorded, seen.driver.as_deref()),
        (Ended::Released, false, Some("ena")),
        "with the identity as recorded, release restores the ENI to ena and removes the record"
    );
}
