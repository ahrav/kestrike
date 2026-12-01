use super::binding::{admitted_volume, controller_of, moved, of_another_kind, standing};
use super::device::{arena, authorities};
use super::owner::{Refused, Shape};
use super::owner_tests::{Scratch, shape};
use crate::bind::mappings_tests::sample;
use crate::bind::{MappingsError, OwnerLock, mappings_path};
use crate::storage::owner_fixture::TestPlatform;

#[test]
fn a_mappings_file_with_an_eni_no_volume_or_another_instance_is_refused() {
    let mappings = sample(None);
    let (nvme, current) = standing(&mappings, Ok(())).unwrap();
    assert!(current);
    let stale = standing(&mappings, Err(MappingsError::Boot));
    assert_eq!(stale, Ok((nvme, false)));
    assert!(standing(&mappings, Err(MappingsError::Instance)).is_err());
    assert!(standing(&mappings, Err(MappingsError::Version)).is_err());
    let mut with_eni = mappings.clone();
    with_eni.eni = Some(crate::bind::mappings_tests::eni(1));
    assert!(standing(&with_eni, Ok(())).is_err());
    let mut empty = mappings.clone();
    empty.nvme = None;
    assert!(standing(&empty, Ok(())).is_err());
    if let Some(local) = of_another_kind(&mappings) {
        assert!(standing(&local, Ok(())).is_err());
    }
}

#[test]
fn the_rig_attaches_the_admitted_volume_of_this_boot_alone() {
    let scratch = Scratch::new();
    let mappings = sample(None);
    let path = mappings_path(scratch.path());
    mappings.write(&path).unwrap();
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let host = (mappings.instance.as_str(), mappings.boot.as_str());
    let (held, _) = standing(&mappings, Ok(())).unwrap();
    let admitted = admitted_volume(&lock, host, "vol0123456789abcdef0", Some(&held));
    assert_eq!(admitted.as_ref(), Ok(&held));
    let replaced = admitted_volume(&lock, host, "vol0123456789abcdef1", None);
    assert_eq!(replaced, Err(Refused::new("mappings-volume")));
    let elsewhere = moved(&held, "0000:00:1e.0");
    let elsewhere = admitted_volume(&lock, host, "vol0123456789abcdef0", Some(&elsewhere));
    assert_eq!(elsewhere, Err(Refused::new("mappings-volume")));
    let by_serial = admitted_volume(&lock, host, "vol0123456789abcdef0", None);
    assert_eq!(by_serial.as_ref(), Ok(&held));
    let controller = controller_of(&held, (held.nsid(), held.capacity()));
    assert!(controller.same_namespace(&held));
    let second = controller_of(&held, (held.nsid() + 1, held.capacity()));
    assert!(!second.same_namespace(&held));
    let resized = controller_of(&held, (held.nsid(), held.capacity() + 4096));
    assert!(!resized.same_namespace(&held));
    let rebooted = (mappings.instance.as_str(), "another boot");
    let stale = admitted_volume(&lock, rebooted, "vol0123456789abcdef0", None);
    assert_eq!(stale, Err(Refused::new("mappings")));
    std::fs::remove_file(&path).unwrap();
    let absent = admitted_volume(&lock, host, "vol0123456789abcdef0", None);
    assert_eq!(absent, Err(Refused::new("mappings")));
}

#[test]
fn a_refused_session_draw_and_a_refused_arena_are_values() {
    let scratch = Scratch::new();
    let mut lock = OwnerLock::acquire(scratch.path()).unwrap();
    let drawn = authorities(&mut lock, 3);
    assert_eq!(drawn.len(), 3);
    for draw in drawn {
        assert_eq!(draw.err(), Some(Refused::new("store")));
    }
    let oversized = Shape {
        concurrency: u32::MAX - 4,
        ..shape()
    };
    let refused = arena(&oversized, TestPlatform::heap(4096)).err();
    let named = Refused::new("arena concurrency: the buffer pools");
    assert_eq!(refused, Some(named));
    assert!(arena(&shape(), TestPlatform::heap(4096)).is_ok());
}
