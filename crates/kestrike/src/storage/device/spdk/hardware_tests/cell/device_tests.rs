use super::binding::{Check, OwnerLock, Record, admitted_volume, controller_of, moved};
use super::device::{arena, authorities};
use super::owner::{Refused, Shape};
use super::owner_tests::{Scratch, shape};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::test_platform::{Fail, Op};

#[test]
fn a_mappings_file_with_an_eni_no_volume_or_another_instance_is_refused() {
    let mappings = Record::sample();
    let (nvme, current) = mappings.standing(Check::Current).unwrap();
    assert!(current);
    assert_eq!(mappings.standing(Check::Boot), Ok((nvme, false)));
    assert!(mappings.standing(Check::Instance).is_err());
    assert!(mappings.standing(Check::Version).is_err());
    let with_eni = mappings.with_eni().standing(Check::Current);
    assert_eq!(with_eni, Err("the mappings file records an ENI".to_owned()));
    assert!(mappings.without_volume().standing(Check::Current).is_err());
    if let Some(local) = mappings.of_another_kind() {
        assert!(local.standing(Check::Current).is_err());
    }
}

#[test]
fn the_rig_attaches_the_admitted_volume_of_this_boot_alone() {
    let scratch = Scratch::new();
    let mappings = Record::sample();
    mappings.write(scratch.path());
    let path = super::binding::mappings_path(scratch.path());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let host = mappings.pair();
    let (held, _) = mappings.standing(Check::Current).unwrap();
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
    let rebooted = (host.0, "another boot");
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
    let platform = TestPlatform::heap(4096);
    let log = platform.log();
    let op = Op::MapHuge(crate::storage::os::HugepageSize::TwoMiB);
    platform.fail_at(Fail {
        op,
        ordinal: 1,
        code: crate::storage::os::OsCode(libc::ENOMEM),
        region: None,
    });
    let unmapped = arena(&shape(), platform).err().unwrap();
    assert!(unmapped.code.starts_with("arena "), "{}", unmapped.code);
    assert_eq!(log.calls(op).len(), 1);
    assert!(arena(&shape(), TestPlatform::heap(4096)).is_ok());
}
