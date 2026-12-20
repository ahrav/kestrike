//! `Binder::release_named` compares the named volume and ENI with the record
//! it read under the state directory's lock. A record of exactly those
//! devices is released as `Binder::release` releases it. Every other record
//! refuses with `OtherRecord` and the recorded IDs, with the record's bytes,
//! the drivers and the kernel's write log as they stood.
//!
//! Each test computes what it saw into plain values, lets its fixture go, and
//! asserts last.

use std::fs;

use super::binder::{BindError, Named, mappings_path};
use super::binder_tests::{ALLOWLISTED, bind_eni, bind_volume, new_binder, observed};
use super::fixture::{BDF, ENI, ENI_BDF, FakeMetadata, Fixture, VOLUME};
use super::mappings::MappingsError;

const OTHER_VOLUME: &str = "vol-0fedcba9876543210";
const OTHER_BDF: &str = "0000:00:1e.0";

/// The recorded IDs of an `OtherRecord` refusal, or the line of any other end.
fn refused(ended: Result<(), BindError>) -> Result<(Option<String>, Option<String>), String> {
    match ended {
        Err(BindError::OtherRecord { volume, eni, .. }) => Ok((volume, eni)),
        Ok(()) => Err("released".to_owned()),
        Err(error) => Err(format!("{error}")),
    }
}

#[test]
fn a_release_that_names_the_recorded_volume_restores_it_and_removes_the_record() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED).is_ok();
    let named = Named {
        volume: Some(VOLUME),
        eni: None,
    };
    let released = binder
        .release_named(&[], named)
        .map_err(|error| format!("{error}"));
    let driver = observed(&fixture, BDF).0;
    let record = mappings_path(&fixture.state_dir()).exists();
    drop(fixture);
    assert!(bound);
    assert_eq!(released, Ok(()));
    assert_eq!(driver.as_deref(), Some("nvme"));
    assert!(!record);
}

/// The record names another volume of the host than the release names. The
/// other volume stays on `vfio-pci`, the record keeps its bytes, and the
/// release issues no kernel write.
#[test]
fn a_release_that_names_another_volume_than_the_record_restores_nothing() {
    let fixture = Fixture::new(4096);
    fixture.controller("nvme2", OTHER_BDF, "vol0fedcba9876543210", 4096);
    let binder = new_binder(&fixture);
    let bound = bind_volume(&binder, OTHER_VOLUME, ALLOWLISTED).is_ok();
    let path = mappings_path(&fixture.state_dir());
    let before = fs::read(&path).ok();
    let writes = binder.kernel.writes.borrow().len();
    let named = Named {
        volume: Some(VOLUME),
        eni: None,
    };
    let ended = refused(binder.release_named(&[], named));
    let after = fs::read(&path).ok();
    let written = binder.kernel.writes.borrow().len() - writes;
    let drivers = (observed(&fixture, OTHER_BDF).0, observed(&fixture, BDF).0);
    drop(fixture);
    assert!(bound);
    assert_eq!(ended, Ok((Some(OTHER_VOLUME.to_owned()), None)));
    assert!(before.is_some() && before == after);
    assert_eq!(written, 0);
    assert_eq!(
        drivers,
        (Some("vfio-pci".to_owned()), Some("nvme".to_owned()))
    );
}

/// An owner's record names a volume and an ENI, and its release restores
/// both. A release that names the volume alone refuses with both recorded
/// IDs, and a release that names both restores both.
#[test]
fn a_release_names_every_device_of_the_record_or_refuses() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let metadata = FakeMetadata::new();
    let bound = bind_eni(&binder, Some(VOLUME), &metadata).is_ok();
    let volume_alone = Named {
        volume: Some(VOLUME),
        eni: None,
    };
    let partial = refused(binder.release_named(&[], volume_alone));
    let held = (observed(&fixture, BDF).0, observed(&fixture, ENI_BDF).0);
    let both = Named {
        volume: Some(VOLUME),
        eni: Some(ENI),
    };
    let whole = binder
        .release_named(&[], both)
        .map_err(|error| format!("{error}"));
    let restored = (observed(&fixture, BDF).0, observed(&fixture, ENI_BDF).0);
    drop(fixture);
    assert!(bound);
    assert_eq!(partial, Ok((Some(VOLUME.to_owned()), Some(ENI.to_owned()))));
    assert_eq!(
        held,
        (Some("vfio-pci".to_owned()), Some("vfio-pci".to_owned()))
    );
    assert_eq!(whole, Ok(()));
    assert_eq!(restored, (Some("nvme".to_owned()), Some("ena".to_owned())));
}

/// A client's record names an ENI alone, and a volume's record names a
/// volume alone. A release that names a device the record lacks refuses with
/// the recorded IDs, and the recorded device stays on `vfio-pci`.
#[test]
fn a_release_that_names_a_device_the_record_lacks_restores_nothing() {
    let client = Fixture::new(4096);
    let binder = new_binder(&client);
    let metadata = FakeMetadata::new();
    let client_bound = bind_eni(&binder, None, &metadata).is_ok();
    let volume = Named {
        volume: Some(VOLUME),
        eni: None,
    };
    let of_client = refused(binder.release_named(&[], volume));
    let eni_driver = observed(&client, ENI_BDF).0;
    drop(client);
    let owner = Fixture::new(4096);
    let binder = new_binder(&owner);
    let owner_bound = bind_volume(&binder, VOLUME, ALLOWLISTED).is_ok();
    let both = Named {
        volume: Some(VOLUME),
        eni: Some(ENI),
    };
    let of_owner = refused(binder.release_named(&[], both));
    let volume_driver = observed(&owner, BDF).0;
    drop(owner);
    assert!(client_bound && owner_bound);
    assert_eq!(of_client, Ok((None, Some(ENI.to_owned()))));
    assert_eq!(eni_driver.as_deref(), Some("vfio-pci"));
    assert_eq!(of_owner, Ok((Some(VOLUME.to_owned()), None)));
    assert_eq!(volume_driver.as_deref(), Some("vfio-pci"));
}

/// The comparison precedes the record's instance and boot check: a record of
/// an earlier boot that names another volume refuses with `OtherRecord`, and
/// one that names the release's volume refuses with `Boot`, as
/// `Binder::release` refuses it.
#[test]
fn a_named_release_compares_the_devices_before_the_record_s_boot() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED).is_ok();
    fixture.file(
        "proc/sys/kernel/random/boot_id",
        "6f2a9a1c-0000-4000-8000-000000000002\n",
    );
    let other = Named {
        volume: Some(OTHER_VOLUME),
        eni: None,
    };
    let unnamed = refused(binder.release_named(&[], other));
    let same = Named {
        volume: Some(VOLUME),
        eni: None,
    };
    let earlier_boot = matches!(
        binder.release_named(&[], same),
        Err(BindError::Mappings(MappingsError::Boot))
    );
    let plain = matches!(
        binder.release(&[]),
        Err(BindError::Mappings(MappingsError::Boot))
    );
    drop(fixture);
    assert!(bound);
    assert_eq!(unnamed, Ok((Some(VOLUME.to_owned()), None)));
    assert!(earlier_boot && plain);
}

/// The refusal's line names the state directory and each recorded ID, with
/// `no volume` or `no ENI` for a kind the record leaves out.
#[test]
fn the_refusal_prints_the_state_directory_and_the_recorded_devices() {
    let line = |volume: Option<&str>, eni: Option<&str>| {
        BindError::OtherRecord {
            state_dir: "/var/lib/kestrike".into(),
            volume: volume.map(str::to_owned),
            eni: eni.map(str::to_owned),
        }
        .to_string()
    };
    assert_eq!(
        line(Some(OTHER_VOLUME), None),
        "OtherRecord: the mappings record in \"/var/lib/kestrike\" names volume \
         \"vol-0fedcba9876543210\" and no ENI, not the devices this release named; nothing was \
         released"
    );
    assert_eq!(
        line(None, Some(ENI)),
        "OtherRecord: the mappings record in \"/var/lib/kestrike\" names no volume and ENI \
         \"eni-0123456789abcdef0\", not the devices this release named; nothing was released"
    );
}
