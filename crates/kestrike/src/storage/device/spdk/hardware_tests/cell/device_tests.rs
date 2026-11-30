use super::device::{admitted_volume, arena, authorities, standing};
use super::owner::{Refused, Shape};
use super::owner_tests::{Scratch, shape};
use crate::bind::mappings_tests::sample;
use crate::bind::{DeviceKind, MappingsError, OwnerLock, mappings_path};
use crate::storage::owner_fixture::TestPlatform;

#[test]
fn a_mappings_file_with_an_eni_no_volume_or_another_instance_is_refused() {
    let mappings = sample(None);
    let nvme = mappings.nvme.as_ref();
    assert_eq!(standing(nvme, false, Ok(())), Ok((nvme.unwrap(), true)));
    let stale = standing(nvme, false, Err(MappingsError::Boot));
    assert_eq!(stale, Ok((nvme.unwrap(), false)));
    assert!(standing(nvme, false, Err(MappingsError::Instance)).is_err());
    assert!(standing(nvme, false, Err(MappingsError::Version)).is_err());
    assert!(standing(nvme, true, Ok(())).is_err());
    assert!(standing(None, false, Ok(())).is_err());
    let mut local = mappings.nvme.clone().unwrap();
    local.kind = DeviceKind::Nvme;
    assert!(standing(Some(&local), false, Ok(())).is_err());
}

#[test]
fn the_rig_attaches_the_admitted_volume_of_this_boot_alone() {
    let scratch = Scratch::new();
    let mappings = sample(None);
    let path = mappings_path(scratch.path());
    mappings.write(&path).unwrap();
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let host = (mappings.instance.as_str(), mappings.boot.as_str());
    let admitted = admitted_volume(&lock, host, "vol0123456789abcdef0");
    assert_eq!(admitted.as_ref(), Ok(mappings.nvme.as_ref().unwrap()));
    let replaced = admitted_volume(&lock, host, "vol0123456789abcdef1");
    assert_eq!(replaced, Err(Refused::new("mappings-volume")));
    let rebooted = (mappings.instance.as_str(), "another boot");
    let stale = admitted_volume(&lock, rebooted, "vol0123456789abcdef0");
    assert_eq!(stale, Err(Refused::new("mappings")));
    std::fs::remove_file(&path).unwrap();
    let absent = admitted_volume(&lock, host, "vol0123456789abcdef0");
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
    assert_eq!(refused, Some(Refused::new("arena")));
    assert!(arena(&shape(), TestPlatform::heap(4096)).is_ok());
}
