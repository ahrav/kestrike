//! The tests model a reboot after a power cut while a bind's mappings record stands in the state directory.
//!
//! The later boot is a second fixture tree that reports [`LATER_BOOT`]. [`boot_behind`] copies the earlier boot's
//! record into the second tree's state directory.

use std::fs;
use std::path::Path;

use super::binder::{BindError, BindRequest, Binder, mappings_path};
use super::binder_tests::{
    ALLOWLISTED, bind_eni, bind_volume, new_binder, observed, untouched, with_secondary,
};
use super::fixture::{BDF, BOOT, ENI_BDF, FakeKernel, Fixture, INSTANCE, VOLUME};
use super::kind::DeviceRequest;
use super::lock::OwnerLock;
use super::mappings::{Mappings, MappingsError};
use crate::failover::admission::AdmissionError;

pub(super) const LATER_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000002";

/// `boot_behind` sets `later`'s boot ID to [`LATER_BOOT`] and copies the mappings record of `earlier`'s state
/// directory, when one exists, into `later`'s state directory.
pub(super) fn boot_behind(earlier: &Fixture, later: &Fixture) {
    later.file("proc/sys/kernel/random/boot_id", &format!("{LATER_BOOT}\n"));
    let record = mappings_path(&earlier.state_dir());
    if record.exists() {
        fs::copy(&record, mappings_path(&later.state_dir())).unwrap();
    }
}

/// `rounds` runs up to three rounds over `later`'s state directory and returns each round's answers. A round binds
/// the volume and, when the bind fails, releases. The rounds end at the first bind that succeeds.
fn rounds(later: &Fixture) -> Vec<(String, String)> {
    let binder = new_binder(later);
    let mut answers = Vec::new();
    for _ in 0..3 {
        let bind = bind_volume(&binder, VOLUME, ALLOWLISTED);
        if bind.is_ok() {
            answers.push(("bound".to_owned(), String::new()));
            break;
        }
        let release = binder.release(&[]);
        answers.push((
            format!("{:?}", bind.err().unwrap()),
            format!("{:?}", release.err()),
        ));
    }
    answers
}

#[test]
fn a_bind_over_a_record_of_an_earlier_boot_replaces_the_record_and_binds() {
    let earlier = Fixture::new(4096);
    let bound = bind_volume(&new_binder(&earlier), VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(bound.boot, BOOT, "premise: the record names the first boot");
    let later = Fixture::new(4096);
    boot_behind(&earlier, &later);
    let record = mappings_path(&later.state_dir());
    let binder = new_binder(&later);
    let again = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(again.boot, LATER_BOOT);
    assert_eq!(Mappings::read(&record).unwrap(), again);
    assert_eq!(
        observed(&later, BDF),
        (Some("vfio-pci".into()), Some("vfio-pci".into()))
    );
    let lock = OwnerLock::acquire(&later.state_dir()).unwrap();
    assert!(
        (lock.mappings().unwrap())
            .check_current(INSTANCE, LATER_BOOT)
            .is_ok()
    );
    drop(lock);
    assert!(matches!(
        bind_volume(&binder, VOLUME, ALLOWLISTED),
        Err(BindError::AlreadyBound)
    ));
    binder.release(&[]).unwrap();
    assert_eq!(observed(&later, BDF), (Some("nvme".into()), None));
    assert!(!record.exists());
}

#[test]
fn a_bind_over_a_record_of_an_earlier_boot_that_names_the_eni_replaces_the_record_and_binds() {
    let (earlier, metadata) = with_secondary();
    bind_eni(&new_binder(&earlier), Some(VOLUME), &metadata).unwrap();
    let (later, metadata) = with_secondary();
    boot_behind(&earlier, &later);
    let binder = new_binder(&later);
    let again = bind_eni(&binder, Some(VOLUME), &metadata).unwrap();
    assert_eq!(again.boot, LATER_BOOT);
    assert_eq!(
        observed(&later, BDF),
        (Some("vfio-pci".into()), Some("vfio-pci".into()))
    );
    assert_eq!(
        observed(&later, ENI_BDF),
        (Some("vfio-pci".into()), Some("vfio-pci".into()))
    );
}

#[test]
fn a_release_of_a_record_of_an_earlier_boot_answers_boot_and_keeps_the_record() {
    let earlier = Fixture::new(4096);
    bind_volume(&new_binder(&earlier), VOLUME, ALLOWLISTED).unwrap();
    let later = Fixture::new(4096);
    boot_behind(&earlier, &later);
    let record = mappings_path(&later.state_dir());
    let bytes = fs::read(&record).unwrap();
    let binder = new_binder(&later);
    assert!(matches!(
        binder.release(&[]),
        Err(BindError::Mappings(MappingsError::Boot))
    ));
    assert!(untouched(&binder));
    assert_eq!(fs::read(&record).unwrap(), bytes);
    let lock = OwnerLock::acquire(&later.state_dir()).unwrap();
    let local = crate::failover::assignment_tests::record();
    assert!(matches!(
        lock.restart_authority(&later.host, local),
        Ok(Err(AdmissionError::Binding))
    ));
}

/// `refused` binds the volume in `later` and returns whether the bind answered `AlreadyBound` with the record's
/// bytes and the kernel's driver files as they stood.
fn refused(later: &Fixture) -> bool {
    let record = mappings_path(&later.state_dir());
    let bytes = fs::read(&record).unwrap();
    let binder = new_binder(later);
    let bind = bind_volume(&binder, VOLUME, ALLOWLISTED);
    matches!(bind, Err(BindError::AlreadyBound))
        && untouched(&binder)
        && fs::read(&record).unwrap() == bytes
}

#[test]
fn a_bind_over_a_record_of_another_boot_whose_controller_stands_on_vfio_answers_already_bound() {
    let fixture = Fixture::new(4096);
    bind_volume(&new_binder(&fixture), VOLUME, ALLOWLISTED).unwrap();
    fixture.file("proc/sys/kernel/random/boot_id", &format!("{LATER_BOOT}\n"));
    assert_eq!(
        observed(&fixture, BDF),
        (Some("vfio-pci".into()), Some("vfio-pci".into())),
        "premise: the controller stands on vfio-pci under the changed boot ID"
    );
    assert!(refused(&fixture));
}

#[test]
fn a_bind_over_a_record_of_this_boot_of_another_instance_of_other_devices_or_of_an_unformed_boot_id_answers_already_bound()
 {
    let same_boot = Fixture::new(4096);
    bind_volume(&new_binder(&same_boot), VOLUME, ALLOWLISTED).unwrap();
    let later = Fixture::new(4096);
    fs::copy(
        mappings_path(&same_boot.state_dir()),
        mappings_path(&later.state_dir()),
    )
    .unwrap();
    assert!(refused(&later), "a record of this boot");

    let earlier = Fixture::new(4096);
    bind_volume(&new_binder(&earlier), VOLUME, ALLOWLISTED).unwrap();
    let later = Fixture::new(4096);
    boot_behind(&earlier, &later);
    later.file(
        "sys/devices/virtual/dmi/id/board_asset_tag",
        "i-0fedcba9876543210\n",
    );
    assert!(refused(&later), "a record of another instance");

    let (earlier, metadata) = with_secondary();
    bind_eni(&new_binder(&earlier), Some(VOLUME), &metadata).unwrap();
    let (later, _) = with_secondary();
    boot_behind(&earlier, &later);
    assert!(
        refused(&later),
        "a bind of the volume alone over a record of the volume and the ENI"
    );

    let earlier = Fixture::new(4096);
    bind_volume(&new_binder(&earlier), VOLUME, ALLOWLISTED).unwrap();
    let (later, metadata) = with_secondary();
    boot_behind(&earlier, &later);
    let record = mappings_path(&later.state_dir());
    let bytes = fs::read(&record).unwrap();
    let binder = new_binder(&later);
    assert!(
        matches!(
            bind_eni(&binder, None, &metadata),
            Err(BindError::AlreadyBound)
        ),
        "a bind of the ENI alone over a record of the volume"
    );
    assert!(untouched(&binder));
    assert_eq!(fs::read(&record).unwrap(), bytes);

    let earlier = Fixture::new(4096);
    bind_volume(&new_binder(&earlier), VOLUME, ALLOWLISTED).unwrap();
    let later = Fixture::new(4096);
    boot_behind(&earlier, &later);
    let binder = new_binder(&later);
    assert!(
        matches!(
            bind_volume(&binder, "vol-0aaaaaaaaaaaaaaaaa", ALLOWLISTED),
            Err(BindError::AlreadyBound)
        ),
        "a bind of another volume"
    );
    assert!(untouched(&binder));

    let unformed = Fixture::new(4096);
    unformed.file("proc/sys/kernel/random/boot_id", "an-earlier-boot\n");
    let bound = bind_volume(&new_binder(&unformed), VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(
        bound.boot, "an-earlier-boot",
        "premise: the record stores the unformed ID"
    );
    let later = Fixture::new(4096);
    boot_behind(&unformed, &later);
    assert!(refused(&later), "a record of an unformed boot ID");
}

#[test]
fn a_boot_behind_a_released_bind_binds_again_at_once() {
    let earlier = Fixture::new(4096);
    let binder = new_binder(&earlier);
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    binder.release(&[]).unwrap();
    let later = Fixture::new(4096);
    boot_behind(&earlier, &later);
    assert_eq!(rounds(&later), [("bound".to_owned(), String::new())]);
}

#[test]
fn the_owner_s_preparation_refuses_a_record_of_an_earlier_boot_and_admits_the_kept_local_record_behind_a_record_of_this_boot()
 {
    use super::authority_tests::{Placement, Setup};
    use crate::failover::assignment_tests::{record, sample, verified};
    let setup = Setup::new();
    let prepare = |setup: &Setup| {
        (setup.lock).prepare_verified(setup.host(), &Placement, verified(&sample()))
    };
    assert!(
        prepare(&setup).is_ok(),
        "premise: the record of the first boot admits the local record"
    );
    let boot_id = setup.host().proc.join("sys/kernel/random/boot_id");
    fs::write(boot_id, format!("{LATER_BOOT}\n")).unwrap();
    assert!(matches!(prepare(&setup), Err(AdmissionError::Binding)));
    let rebound = Mappings {
        boot: LATER_BOOT.to_owned(),
        ..super::mappings_tests::sample(None)
    };
    rebound.write(&mappings_path(&setup.state)).unwrap();
    assert_eq!(prepare(&setup).unwrap().into_record(), record());
}

/// `bind_beside` binds `volume` under `binder` beside the other owner's state directory `other`.
fn bind_beside(
    binder: &Binder<FakeKernel>,
    volume: &str,
    other: &Path,
) -> Result<Mappings, BindError> {
    let manifest = Fixture::manifest_of(&binder.host);
    binder.bind(&BindRequest {
        device: Some(DeviceRequest::ebs(volume)),
        eni: None,
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[other.to_owned()],
    })
}

#[test]
fn another_owner_s_record_of_an_earlier_boot_refuses_a_bind_of_the_address_it_names_until_that_owner_binds_again()
 {
    const MOVED: &str = "0000:00:1e.0";
    const BESIDE: &str = "vol-0bbbbbbbbbbbbbbbbb";
    let earlier = Fixture::new(4096);
    let recorded = bind_volume(&new_binder(&earlier), VOLUME, ALLOWLISTED).unwrap();
    let later = Fixture::new(4096);
    boot_behind(&earlier, &later);
    fs::remove_file(mappings_path(&later.state_dir())).unwrap();
    later.controller("nvme2", MOVED, "vol0bbbbbbbbbbbbbbbbb", 4096);
    // The other owner's record of the earlier boot names the address that holds the second volume in this boot.
    let other = later.root.join("other-owner");
    fs::create_dir(&other).unwrap();
    let mut stale = recorded.clone();
    stale.nvme.as_mut().unwrap().bdf = MOVED.to_owned();
    stale.write(&mappings_path(&other)).unwrap();
    let own = new_binder(&later);
    let beside = Binder {
        host: later.host.clone(),
        kernel: FakeKernel::new(&later.host),
        state_dir: other.clone(),
    };
    assert!(
        matches!(
            bind_beside(&own, BESIDE, &other),
            Err(BindError::OtherOwner { ref bdf, ref state_dir }) if bdf == MOVED && *state_dir == other
        ),
        "the other owner's record of the earlier boot names the requested address"
    );
    assert!(untouched(&own));
    let rebound = bind_beside(&beside, VOLUME, &later.state_dir()).unwrap();
    assert_eq!(
        (rebound.boot.as_str(), rebound.nvme.unwrap().bdf.as_str()),
        (LATER_BOOT, BDF)
    );
    let bound = bind_beside(&own, BESIDE, &other).unwrap();
    assert_eq!(bound.nvme.unwrap().bdf, MOVED);
}
