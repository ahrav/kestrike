//! The tests model a reboot after a power cut while a bind's mappings record stands in the state directory.
//!
//! The later boot is a second fixture tree that reports [`LATER_BOOT`]. [`boot_behind`] copies the earlier boot's
//! record into the second tree's state directory.

use std::fs;

use super::binder::{BindError, mappings_path};
use super::binder_tests::{
    ALLOWLISTED, bind_eni, bind_volume, new_binder, observed, untouched, with_secondary,
};
use super::fixture::{BDF, BOOT, ENI_BDF, Fixture, INSTANCE, VOLUME};
use super::lock::OwnerLock;
use super::mappings::MappingsError;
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
fn a_record_of_an_earlier_boot_refuses_each_bind_and_each_release_until_the_record_is_removed_by_hand()
 {
    let earlier = Fixture::new(4096);
    let bound = bind_volume(&new_binder(&earlier), VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(bound.boot, BOOT, "premise: the record names the first boot");
    let later = Fixture::new(4096);
    boot_behind(&earlier, &later);
    let record = mappings_path(&later.state_dir());
    let bytes = fs::read(&record).unwrap();
    let binder = new_binder(&later);
    for round in 0..3 {
        assert!(
            matches!(
                bind_volume(&binder, VOLUME, ALLOWLISTED),
                Err(BindError::AlreadyBound)
            ),
            "round {round}: a bind over the earlier boot's record"
        );
        assert!(
            matches!(
                binder.release(&[]),
                Err(BindError::Mappings(MappingsError::Boot))
            ),
            "round {round}: a release of the earlier boot's record"
        );
    }
    assert!(untouched(&binder), "no call wrote a driver file");
    assert_eq!(fs::read(&record).unwrap(), bytes, "the record stands");
    assert_eq!(observed(&later, BDF), (Some("nvme".into()), None));
    let lock = OwnerLock::acquire(&later.state_dir()).unwrap();
    assert!(matches!(
        lock.mappings().unwrap().check_current(INSTANCE, LATER_BOOT),
        Err(MappingsError::Boot)
    ));
    let local = crate::failover::assignment_tests::record();
    assert!(
        matches!(
            lock.restart_authority(&later.host, local),
            Ok(Err(AdmissionError::Binding))
        ),
        "the owner's restart refuses the record as its attach's binding"
    );
    drop(lock);
    fs::remove_file(&record).unwrap();
    let again = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(again.boot, LATER_BOOT);
    assert_eq!(
        observed(&later, BDF),
        (Some("vfio-pci".into()), Some("vfio-pci".into()))
    );
}

#[test]
fn a_record_of_an_earlier_boot_that_names_the_eni_refuses_each_bind_and_each_release() {
    let (earlier, metadata) = with_secondary();
    bind_eni(&new_binder(&earlier), Some(VOLUME), &metadata).unwrap();
    let (later, metadata) = with_secondary();
    boot_behind(&earlier, &later);
    let binder = new_binder(&later);
    for round in 0..3 {
        assert!(
            matches!(
                bind_eni(&binder, Some(VOLUME), &metadata),
                Err(BindError::AlreadyBound)
            ),
            "round {round}"
        );
        assert!(
            matches!(
                binder.release(&[]),
                Err(BindError::Mappings(MappingsError::Boot))
            ),
            "round {round}"
        );
    }
    assert!(untouched(&binder));
    assert_eq!(observed(&later, BDF), (Some("nvme".into()), None));
    assert_eq!(observed(&later, ENI_BDF), (Some("ena".into()), None));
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
