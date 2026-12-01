use std::path::{Path, PathBuf};

use super::binding::{Check, OwnerLock, Record, admitted_volume, controller_of, moved};
use super::device::{arena, authorities, drawn};
use super::measure::{Device, Standing, advanced, as_admitted};
use super::measure_steps_tests::freed;
use super::owner::{
    Refused, Shape, keep_store, recover_store, remove_store, settle_store, store_absent,
};
use super::owner_tests::{Scratch, shape};
use super::record::Binding;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::test_platform::{Fail, Op};

pub(crate) struct BuildScratch(PathBuf);

impl BuildScratch {
    pub(crate) fn new() -> Self {
        let executable = std::env::current_exe().unwrap();
        let beside = executable.parent().unwrap();
        Self(crate::scratch::own_dir(beside, "cell-store", 0o700))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for BuildScratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

#[test]
fn the_soak_store_draws_rising_sessions_and_the_advance_passes_the_last_one_behind_a_zeroing() {
    let scratch = BuildScratch::new();
    let state = scratch.path();
    Record::sample().write(state);
    let locked = || freed(|| OwnerLock::acquire(state).map_err(|_| "the owner lock".to_owned()));
    let mut lock = locked().unwrap();
    assert_eq!(recover_store(state), Ok(()));
    let sessions = |lock: &mut OwnerLock, count: usize| -> Vec<u64> {
        let drawn = authorities(lock, count).into_iter();
        drawn.map(|draw| draw.unwrap().session().get()).collect()
    };
    let ahead = sessions(&mut lock, 6);
    assert!(ahead.windows(2).all(|pair| pair[0] < pair[1]), "{ahead:?}");
    let last = ahead[5];

    assert_eq!(keep_store(state), Ok(()));
    assert_eq!(store_absent(state), Ok(true));
    let fresh = drawn(&mut lock).unwrap();
    assert!(fresh <= last, "{fresh} {last}");
    assert_eq!(settle_store(state, true, false), Ok(()));
    let resumed = drawn(&mut lock).unwrap();
    assert!(resumed > last, "{resumed} {last}");

    assert_eq!(keep_store(state), Ok(()));
    assert_eq!(recover_store(state), Ok(()));
    let recovered = drawn(&mut lock).unwrap();
    assert!(recovered > resumed, "{recovered} {resumed}");

    let step = ahead[1] - ahead[0];
    let needed = usize::try_from((recovered - ahead[0]) / step).unwrap() + 2;
    let tries = usize::try_from(recovered).unwrap().saturating_add(2);
    assert!(needed <= tries, "{needed} {tries}");
    assert_eq!(remove_store(state), Ok(()));
    assert_eq!(store_absent(state), Ok(true));
    assert_eq!(settle_store(state, false, true), Ok(()));
    assert!(!advanced(|| drawn(&mut lock), recovered, needed - 1));
    assert_eq!(remove_store(state), Ok(()));
    let mut draws = 0;
    let counted = |lock: &mut OwnerLock, draws: &mut usize| {
        *draws += 1;
        drawn(lock)
    };
    assert!(advanced(
        || counted(&mut lock, &mut draws),
        recovered,
        tries
    ));
    assert_eq!(draws, needed);
    let next = drawn(&mut lock).unwrap();
    assert!(next > recovered, "{next} {recovered}");
    drop(lock);

    let mut lock = locked().unwrap();
    let reopened = drawn(&mut lock).unwrap();
    assert!(reopened > next, "{reopened} {next}");
}

#[test]
fn a_fresh_bind_is_held_to_the_admitted_serial_controller_and_namespace() {
    let (held, _) = Record::sample().standing(Check::Current).unwrap();
    let whole = controller_of(&held, (held.nsid(), held.capacity()));
    let admitted = Device {
        serial: held.serial().to_owned(),
        namespace: whole.namespace().to_owned(),
        size: held.capacity(),
        step: Binding::Bind,
        bound: None,
        resolved: Some(whole),
        boot: super::binding::BOOT.to_owned(),
    };
    assert_eq!(as_admitted(&admitted, held.clone()), Ok(held.clone()));

    let why = "bind: the bound volume is not the admitted controller and namespace";
    let refusal = Err((why.to_owned(), Standing::Unrestored));
    let elsewhere = moved(&held, "0000:00:1e.0");
    assert_eq!(as_admitted(&admitted, elsewhere), refusal);
    let renumbered = (held.nsid() + 1, held.capacity());
    let resized = (held.nsid(), held.capacity() + 4096);
    for (nsid, capacity) in [renumbered, resized] {
        let other = Device {
            resolved: Some(controller_of(&held, (nsid, capacity))),
            ..admitted.clone()
        };
        assert_eq!(as_admitted(&other, held.clone()), refusal);
    }
    let renamed = Device {
        serial: "vol0123456789abcdef1".to_owned(),
        ..admitted.clone()
    };
    assert_eq!(as_admitted(&renamed, held.clone()), refusal);
    let unresolved = Device {
        resolved: None,
        ..admitted
    };
    assert_eq!(as_admitted(&unresolved, held), refusal);
}
