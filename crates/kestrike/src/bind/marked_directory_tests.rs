//! Bind and release check the boot mark under the owner lock before inspecting the record or accessing
//! devices.

use std::fs;

use super::binder::{BindError, Binder, VFIO, mappings_path};
use super::binder_tests::{
    LATER_BOOT, bind_eni, held_state, kernel_logs, new_binder, observed, rebooted, request,
};
use super::fixture::{BDF, BOOT, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME};
use super::{BootMarkRefusal, OwnerLock};

pub(super) const MARK: &str = "cell-unstopped";
const ASIDE: &str = "cell-unstopped.4242.aside";
const THIRD_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000003";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    Release,
    ReleaseVolume,
    ReleaseDetached,
    Bind,
    BindEarlier,
}

pub(super) const ACTS: [Act; 5] = [
    Act::Release,
    Act::ReleaseVolume,
    Act::ReleaseDetached,
    Act::Bind,
    Act::BindEarlier,
];

pub(super) fn laid_out(act: Act) -> (Fixture, Binder<FakeKernel>, &'static str) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    fs::create_dir_all(&binder.state_dir).unwrap();
    match act {
        Act::Release | Act::ReleaseVolume => {
            bind_eni(&binder, Some(VOLUME), &FakeMetadata::new())
                .expect("premise: the owner's bind");
            (fixture, binder, BOOT)
        }
        Act::Bind => (fixture, binder, BOOT),
        Act::ReleaseDetached | Act::BindEarlier => {
            rebooted(&fixture, &binder, (true, true));
            (fixture, binder, LATER_BOOT)
        }
    }
}

pub(super) fn run(act: Act, binder: &Binder<FakeKernel>) -> Result<(), BindError> {
    let (metadata, manifest) = (FakeMetadata::new(), Fixture::manifest_of(&binder.host));
    let both = request(true, true, &metadata, &manifest, &[]);
    match act {
        Act::Release => binder.release_found(&held_state(binder), &[]).0.map(drop),
        Act::ReleaseVolume => binder
            .release_expecting(&held_state(binder), &[], VOLUME, false)
            .0
            .map(drop),
        Act::ReleaseDetached => binder
            .release_expecting(&held_state(binder), &[], VOLUME, true)
            .0
            .map(drop),
        Act::Bind => binder.bind(&both).map(drop),
        Act::BindEarlier => binder.bind_earlier(&both).0.map(drop),
    }
}

type Entries = Vec<(String, Option<Vec<u8>>)>;
type Drivers = [(Option<String>, Option<String>); 2];

pub(super) fn standing(
    fixture: &Fixture,
    binder: &Binder<FakeKernel>,
) -> (Entries, Drivers, [usize; 4]) {
    let mut entries: Entries = fs::read_dir(&binder.state_dir)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_name() != "bind.lock")
        .map(|entry| {
            let regular = fs::symlink_metadata(entry.path()).unwrap().is_file();
            let bytes = regular.then(|| fs::read(entry.path()).unwrap());
            (entry.file_name().into_string().unwrap(), bytes)
        })
        .collect();
    entries.sort();
    let drivers = [BDF, ENI_BDF].map(|bdf| observed(fixture, bdf));
    (entries, drivers, kernel_logs(binder))
}

pub(super) fn plant(binder: &Binder<FakeKernel>, name: &str, held: &str) {
    fs::write(binder.state_dir.join(name), held).unwrap();
}

#[test]
fn a_release_and_a_bind_under_a_mark_of_the_running_boot_refuse_and_change_nothing() {
    for act in ACTS {
        let (fixture, binder, boot) = laid_out(act);
        plant(&binder, MARK, boot);
        let before = standing(&fixture, &binder);
        let refused = run(act, &binder);
        assert!(
            matches!(refused, Err(BindError::Marked(BootMarkRefusal::Current))),
            "{act:?}: {refused:?}"
        );
        assert_eq!(standing(&fixture, &binder), before, "{act:?}");
    }
}

#[test]
fn a_bind_over_a_marked_directory_that_holds_a_record_answers_the_mark() {
    let (fixture, binder, boot) = laid_out(Act::Release);
    let unmarked = run(Act::Bind, &binder);
    assert!(
        matches!(unmarked, Err(BindError::AlreadyBound { .. })),
        "premise, the look at the record's name refuses the bind: {unmarked:?}"
    );
    plant(&binder, MARK, boot);
    let before = standing(&fixture, &binder);
    let refused = run(Act::Bind, &binder);
    assert!(
        matches!(refused, Err(BindError::Marked(BootMarkRefusal::Current))),
        "the mark's check precedes the look at the record's name: {refused:?}"
    );
    assert_eq!(standing(&fixture, &binder), before);
}

#[test]
fn a_mark_of_another_boot_bars_neither_a_release_nor_a_bind_and_stays_as_it_stood() {
    for act in ACTS {
        let (fixture, binder, _) = laid_out(act);
        plant(&binder, MARK, THIRD_BOOT);
        run(act, &binder).unwrap_or_else(|refused| panic!("{act:?}: {refused:?}"));
        let bound = matches!(act, Act::Bind | Act::BindEarlier);
        let (nvme, eni) = match bound {
            true => (VFIO, VFIO),
            false => ("nvme", "ena"),
        };
        let drivers = [BDF, ENI_BDF].map(|bdf| observed(&fixture, bdf).0);
        assert_eq!(
            drivers,
            [Some(nvme.to_owned()), Some(eni.to_owned())],
            "{act:?}"
        );
        assert_eq!(
            mappings_path(&binder.state_dir).exists(),
            bound,
            "{act:?}: the record"
        );
        assert_eq!(
            fs::read(binder.state_dir.join(MARK)).ok().as_deref(),
            Some(THIRD_BOOT.as_bytes()),
            "{act:?}: the stale mark"
        );
    }
}

#[test]
fn an_entry_set_aside_that_holds_the_running_boot_refuses_a_release_and_a_bind() {
    for act in ACTS {
        let (fixture, binder, boot) = laid_out(act);
        plant(&binder, ASIDE, boot);
        let before = standing(&fixture, &binder);
        let refused = run(act, &binder);
        let Err(BindError::Marked(BootMarkRefusal::Aside(name, judged))) = &refused else {
            panic!("{act:?}: {refused:?}");
        };
        assert_eq!(name.to_str(), Some(ASIDE), "{act:?}");
        assert!(
            matches!(**judged, BootMarkRefusal::Current),
            "{act:?}: {judged:?}"
        );
        assert_eq!(standing(&fixture, &binder), before, "{act:?}");
    }
}

#[derive(Debug, Clone, Copy)]
enum Planted {
    NoBootId,
    Directory,
    BootUnread,
}

#[test]
fn an_entry_that_reads_as_no_stale_mark_refuses_a_release_and_a_bind_as_an_admission_refuses_it() {
    for planted in [Planted::NoBootId, Planted::Directory, Planted::BootUnread] {
        for act in [Act::Release, Act::Bind] {
            let (fixture, binder, boot) = laid_out(Act::Release);
            let boot = match planted {
                Planted::NoBootId => {
                    plant(&binder, MARK, "no boot's id");
                    Some(boot)
                }
                Planted::Directory => {
                    fs::create_dir(binder.state_dir.join(MARK)).unwrap();
                    Some(boot)
                }
                Planted::BootUnread => {
                    plant(&binder, MARK, THIRD_BOOT);
                    fs::remove_file(fixture.root.join("proc/sys/kernel/random/boot_id")).unwrap();
                    None
                }
            };
            let before = standing(&fixture, &binder);
            let refused = run(act, &binder);
            let Err(BindError::Marked(refusal)) = &refused else {
                panic!("{planted:?}, {act:?}: {refused:?}");
            };
            let named = match planted {
                Planted::NoBootId => matches!(refusal, BootMarkRefusal::Malformed),
                Planted::Directory => matches!(refusal, BootMarkRefusal::Step("read", _)),
                Planted::BootUnread => matches!(refusal, BootMarkRefusal::Unread),
            };
            assert!(named, "{planted:?}, {act:?}: {refusal:?}");
            let admission = OwnerLock::acquire(&binder.state_dir)
                .expect("premise: the owner lock is free behind the refusal")
                .admit_boot(boot)
                .expect_err("premise: an owner's admission refuses the entry");
            assert_eq!(
                refusal.to_string(),
                admission.to_string(),
                "{planted:?}, {act:?}"
            );
            assert_eq!(standing(&fixture, &binder), before, "{planted:?}, {act:?}");
        }
    }
}
