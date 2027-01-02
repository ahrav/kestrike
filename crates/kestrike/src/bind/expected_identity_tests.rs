//! One expected controller identity for resolution and release.
//!
//! A host resolves a volume only when the controller carries the identity
//! the host expects (`Host::expecting`), and `release` admits a recorded
//! address by that same identity's PCI pair. The record, and the identity
//! the bind saw, grant no release authority.
//!
//! Each test retypes or keeps the fixture's controller, writes its record
//! with the controller on `vfio-pci`, and releases through two binders
//! whose hosts expect different identities. No bind of the volume runs, so
//! no process walk does.

use std::fs;
use std::os::unix::fs::DirBuilderExt;

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{GUEST, guest_binder, guest_fixture, new_binder, observed, untouched};
use super::fake_routes4;
use super::fixture::{BDF, FakeKernel, Fixture, VOLUME};
use super::host::Kernel;
use super::identity::{ControllerIdentity, IdentityError};
use super::kind::{DeviceKind, DeviceRequest};
use super::mappings::{Mappings, NvmeBinding};

/// Writes the record of the fixture's controller as a host expecting `controller` resolves it, and moves
/// the controller to `vfio-pci` with the three driver writes a bind makes. No bind of the volume runs, so
/// no process walk does. Returns the record's bytes.
pub(super) fn recorded_on_vfio(
    fixture: &Fixture,
    controller: ControllerIdentity,
) -> Result<Vec<u8>, String> {
    let host = fixture.host.clone().expecting(controller);
    let resolved = host
        .resolve(&DeviceRequest::ebs(VOLUME))
        .map_err(|error| format!("premise: the expecting host resolves the volume: {error:?}"))?;
    let (instance, boot) = host
        .shown_instance_and_boot()
        .ok_or("premise: the fixture shows an instance and a boot")?;
    let (driver, original_override) = observed(fixture, &resolved.bdf);
    let mappings = Mappings {
        instance,
        boot,
        wc: Fixture::manifest_of(&host),
        nvme: Some(NvmeBinding {
            volume: VOLUME.to_owned(),
            bdf: resolved.bdf.clone(),
            nsid: resolved.nsid,
            sector_size: resolved.sector_size,
            capacity: resolved.capacity,
            original_driver: driver.ok_or("premise: the controller starts on a driver")?,
            original_override,
            kind: resolved.kind,
            serial: resolved.serial.clone(),
            pci: resolved.pci,
        }),
        eni: None,
        marks: crate::bind::Marks::default(),
    };
    let path = mappings_path(&fixture.state_dir());
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(fixture.state_dir())
        .map_err(|error| format!("premise: the state directory: {error}"))?;
    mappings
        .write(&path)
        .map_err(|error| format!("premise: the record is written: {error}"))?;
    let kernel = fake_routes4::kernel(&host);
    let moves = [
        (host.pci(&resolved.bdf).join("driver_override"), "vfio-pci"),
        (host.unbind_file("nvme"), resolved.bdf.as_str()),
        (host.bind_file("vfio-pci"), resolved.bdf.as_str()),
    ];
    for (file, value) in moves {
        kernel
            .write(&file, value)
            .map_err(|error| format!("premise: the move to vfio-pci: {error}"))?;
    }
    if observed(fixture, &resolved.bdf).0.as_deref() != Some("vfio-pci") {
        return Err("premise: the controller is on vfio-pci before release".to_owned());
    }
    fs::read(&path).map_err(|error| format!("premise: the record is readable: {error}"))
}

/// What one release left behind, decided while the fixture is alive.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    /// `Ok`, `NotRecorded`, or the debug text of any other refusal.
    result: String,
    /// Whether the binder's kernel saw no write.
    untouched: bool,
    /// The driver the controller is on after the release.
    driver: Option<String>,
    /// The record's bytes after the release, `None` when the file is gone.
    record: Option<Vec<u8>>,
}

fn release(fixture: &Fixture, binder: &Binder<FakeKernel>) -> Outcome {
    let result = match binder.release(&[]) {
        Ok(()) => "Ok".to_owned(),
        Err(BindError::NotRecorded(_)) => "NotRecorded".to_owned(),
        Err(other) => format!("{other:?}"),
    };
    Outcome {
        result,
        untouched: untouched(binder),
        driver: observed(fixture, BDF).0,
        record: fs::read(mappings_path(&fixture.state_dir())).ok(),
    }
}

/// A controller of the test identity. Resolution: the host expecting the test identity resolves
/// the volume and the host expecting the EBS identity refuses it as `KindModel`. Release, over a record of that
/// controller with the controller on `vfio-pci`: the binder whose host expects the EBS identity refuses
/// `NotRecorded`, writes nothing and keeps the record's bytes; the binder whose host expects the test
/// identity then restores the controller to `nvme` and removes the record. The same expected identity
/// decides both.
#[test]
fn the_expected_identity_that_resolves_a_test_controller_is_the_one_that_releases_it() {
    let fixture = guest_fixture();
    let resolves_expected = fixture
        .host
        .clone()
        .expecting(GUEST)
        .resolve(&DeviceRequest::ebs(VOLUME))
        .map(|controller| controller.bdf);
    let resolves_default = fixture
        .host
        .resolve(&DeviceRequest::ebs(VOLUME))
        .map(|controller| controller.bdf);
    let written = recorded_on_vfio(&fixture, GUEST);
    let refused = release(&fixture, &guest_binder(&fixture, ControllerIdentity::EBS));
    let released = release(&fixture, &guest_binder(&fixture, GUEST));
    drop(fixture);

    assert_eq!(resolves_expected, Ok(BDF.to_owned()));
    assert_eq!(
        resolves_default,
        Err(IdentityError::KindModel {
            kind: DeviceKind::Ebs,
            read: Some(GUEST.model.to_owned())
        })
    );
    let written = written.expect("the test's premises hold");
    assert_eq!(
        refused,
        Outcome {
            result: "NotRecorded".to_owned(),
            untouched: true,
            driver: Some("vfio-pci".to_owned()),
            record: Some(written),
        },
        "a host expecting the EBS identity releases no controller of the test identity"
    );
    assert_eq!(
        (
            released.result.as_str(),
            released.driver.as_deref(),
            released.record
        ),
        ("Ok", Some("nvme"), None),
        "release admits the recorded address by the PCI identity its host expects"
    );
}

/// The counterpart on an EBS controller: the same steps with the identities exchanged. The default host
/// resolves `VOLUME`; a host expecting `GUEST` returns `IdentityError::KindModel` with the EBS
/// controller's model. When the record identifies the EBS controller on `vfio-pci`, a binder whose
/// host expects `GUEST` returns `NotRecorded`,
/// writes nothing, runs no command and keeps the record, and the default binder restores the controller and
/// removes the record. The record itself, written for an EBS controller, grants the test host no release.
#[test]
fn a_host_expecting_a_test_identity_releases_no_ebs_controller() {
    let fixture = Fixture::new(4096);
    let resolves_default = fixture
        .host
        .resolve(&DeviceRequest::ebs(VOLUME))
        .map(|controller| controller.bdf);
    let resolves_test = fixture
        .host
        .clone()
        .expecting(GUEST)
        .resolve(&DeviceRequest::ebs(VOLUME))
        .map(|controller| controller.bdf);
    let written = recorded_on_vfio(&fixture, ControllerIdentity::EBS);
    let pci = fixture.host.pci_id(BDF);
    let refusing = guest_binder(&fixture, GUEST);
    let refused = release(&fixture, &refusing);
    let commands = refusing.kernel.runs.borrow().clone();
    let released = release(&fixture, &new_binder(&fixture));
    drop(refusing);
    drop(fixture);

    assert_ne!(
        ControllerIdentity::EBS.pci,
        GUEST.pci,
        "premise: the test identity differs from the EBS controller's"
    );
    assert_eq!(resolves_default, Ok(BDF.to_owned()));
    assert_eq!(
        resolves_test,
        Err(IdentityError::KindModel {
            kind: DeviceKind::Ebs,
            read: Some(ControllerIdentity::EBS.model.to_owned())
        })
    );
    let written = written.expect("the test's premises hold");
    assert_eq!(
        pci,
        Some(ControllerIdentity::EBS.pci),
        "premise: the recorded controller keeps its EBS PCI identity when release runs"
    );
    assert_eq!(
        refused,
        Outcome {
            result: "NotRecorded".to_owned(),
            untouched: true,
            driver: Some("vfio-pci".to_owned()),
            record: Some(written),
        },
        "the record and the identity the bind saw grant no release authority"
    );
    assert_eq!(
        commands,
        Vec::<String>::new(),
        "the refusing release runs no command"
    );
    assert_eq!(
        (
            released.result.as_str(),
            released.driver.as_deref(),
            released.record
        ),
        ("Ok", Some("nvme"), None),
        "the default host releases the EBS controller it resolves"
    );
}
