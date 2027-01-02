//! A release that names the volume it expects.
//!
//! [`Binder::release_expecting`] is a release whose caller names a volume.
//! It reads its record under the owner lock and checks the record's instance
//! and boot as every release does, then compares the named volume, in its
//! `vol-` form, with the volume the record names, ahead of the check of the
//! record's manifest. Where the two are one, it
//! ends as a release that names no volume: it restores a record of the
//! running boot and clears a record of an earlier boot. Where the record
//! names another volume, or none, as the record of an ENI alone does, it
//! refuses with `OtherVolume` ahead of every device lock, driver write and
//! command, and leaves the record's entry, time and bytes as they stood.
//!
//! No case binds a volume, so no process walk runs: a controller's record is
//! written through the record's own writer (`recorded_on_vfio`), and an ENI's
//! by a bind of the ENI alone.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::binder::{BindError, Binder, Released, mappings_path};
use super::binder_tests::{aged, bind_eni, kernel_logs, new_binder, observed, rewritten, standing};
use super::expected_identity_tests::recorded_on_vfio;
use super::fixture::{
    BDF, BOOT, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, owner_dir, record_at,
};
use super::identity::ControllerIdentity;
use super::mappings::MappingsError;
use super::replay_control::ahead_of;

/// A volume ID of the tool's grammar that no record of these cases names,
/// in its `vol-` form and in its `vol` form.
const OTHER: &str = "vol-0fedcba9876543210";
const OTHER_BARE: &str = "vol0fedcba9876543210";

const LATER_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000002";

/// The boot a case's record names, as the host reads its own at the release.
#[derive(Debug, Clone, Copy)]
enum Boot {
    Running,
    Earlier,
}

/// Leaves a record of the fixture's controller that names [`VOLUME`] and
/// returns its path: a record of the running boot with the controller on
/// `vfio-pci`, or one of an earlier boot with the controller back on `nvme`
/// and the host on [`LATER_BOOT`].
fn recorded(fixture: &Fixture, boot: Boot) -> PathBuf {
    let record = recorded_on_vfio(fixture, ControllerIdentity::EBS)
        .expect("premise: the controller's record, with the controller on vfio-pci");
    let path = mappings_path(&fixture.state_dir());
    if let Boot::Earlier = boot {
        let restored = new_binder(fixture).release(&[]);
        restored.expect("premise: the controller back on nvme");
        record_at(&path, record).expect("premise: the record of the earlier boot");
        fixture.file("proc/sys/kernel/random/boot_id", &format!("{LATER_BOOT}\n"));
    }
    path
}

/// How a release ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Released(Released),
    OtherVolume {
        expected: String,
        recorded: Option<String>,
    },
    /// A held owner lock or device lock.
    Locked,
    /// Any other refusal, by its first line.
    Refused(String),
}

fn ended(result: Result<Released, BindError>) -> Ended {
    match result {
        Ok(released) => Ended::Released(released),
        Err(BindError::OtherVolume { expected, recorded }) => {
            Ended::OtherVolume { expected, recorded }
        }
        Err(BindError::Lock(error)) if error.kind() == io::ErrorKind::WouldBlock => Ended::Locked,
        Err(other) => Ended::Refused(other.to_string()),
    }
}

/// What a refusal ahead of the device locks leaves as it stood: the
/// record's entry, time and bytes, the counts of the fake kernel's writes,
/// commands, solicitations and group opens, and the driver and override of
/// a device.
type Left = (
    (u64, u32, std::time::SystemTime, Option<Vec<u8>>),
    [usize; 4],
    (Option<String>, Option<String>),
);

/// [`Left`] as it stands for the record at `record` and the device at `bdf`.
fn left(fixture: &Fixture, binder: &Binder<FakeKernel>, record: &Path, bdf: &str) -> Left {
    (
        standing(record),
        kernel_logs(binder),
        observed(fixture, bdf),
    )
}

/// The recorded volume, in either form of its ID, passes the comparison,
/// and the release then ends as one that names no volume: it restores a
/// record of the running boot and clears a record of an earlier boot,
/// which writes no driver file and runs no command. An implementation that
/// compares the named text as given refuses the `vol` form, and one that
/// refuses every record of an earlier boot fails the third row.
#[test]
fn a_release_that_names_the_recorded_volume_ends_as_a_release_that_names_none() {
    let cleared = Released::Cleared {
        boot: BOOT.to_owned(),
    };
    let rows = [
        (Boot::Running, VOLUME, Released::Restored),
        (Boot::Running, "vol0123456789abcdef0", Released::Restored),
        (Boot::Earlier, VOLUME, cleared),
    ];
    for (boot, named, expected) in rows {
        let fixture = Fixture::new(4096);
        let record = recorded(&fixture, boot);
        let binder = new_binder(&fixture);
        assert_eq!(
            ended(binder.release_expecting(&[], named, false).0),
            Ended::Released(expected),
            "{boot:?}, {named}"
        );
        assert!(!record.exists(), "{boot:?}, {named}: the record is gone");
        assert_eq!(
            observed(&fixture, BDF),
            (Some("nvme".to_owned()), None),
            "{boot:?}, {named}: the controller is on nvme with no override"
        );
        if let Boot::Earlier = boot {
            assert_eq!(kernel_logs(&binder), [0; 4], "the clear's kernel logs");
        }
    }
}

/// The case of another volume, over `release`, the release under test. The
/// record names [`VOLUME`], the call names [`OTHER`] in each form of its ID,
/// and another holder has the controller's device lock: the refusal is
/// `OtherVolume` and not the lock's, so the comparison stands ahead of the
/// device locks, it names the expected volume in its `vol-` form, and it
/// leaves the record, the kernel's logs and the controller as they stood.
/// The same call with the recorded volume reaches the held lock.
fn another_volume_refuses_ahead_of_the_device_locks(
    release: impl Fn(&Binder<FakeKernel>, &str) -> Result<Released, BindError>,
) {
    for boot in [Boot::Running, Boot::Earlier] {
        let fixture = Fixture::new(4096);
        let record = recorded(&fixture, boot);
        aged(&record);
        let binder = new_binder(&fixture);
        let held = fixture.lock_device(BDF);
        let before = left(&fixture, &binder, &record, BDF);
        for named in [OTHER, OTHER_BARE] {
            assert_eq!(
                ended(release(&binder, named)),
                Ended::OtherVolume {
                    expected: OTHER.to_owned(),
                    recorded: Some(VOLUME.to_owned()),
                },
                "{boot:?}, {named}: a release that names another volume than its record's, under a held \
                 device lock"
            );
        }
        assert_eq!(
            left(&fixture, &binder, &record, BDF),
            before,
            "{boot:?}: the record's entry, time and bytes, the kernel's logs and the controller"
        );
        assert_eq!(
            ended(release(&binder, VOLUME)),
            Ended::Locked,
            "{boot:?}, control: the recorded volume passes the comparison and meets the held lock"
        );
        drop(held);
    }
}

#[test]
fn a_release_that_names_another_volume_refuses_ahead_of_every_device_lock_write_and_command() {
    another_volume_refuses_ahead_of_the_device_locks(|binder, named| {
        binder.release_expecting(&[], named, false).0
    });
}

/// A release that names its volume hands the other owners' directories it
/// was given to the release it runs. The record of an earlier boot names
/// [`VOLUME`], and a second directory holds a record of the same address.
/// With that directory named, another volume refuses as `OtherVolume`, ahead
/// of the consult, and the recorded volume as `OtherOwner`; both leave the
/// record, the kernel's logs and the controller as they stood. An entry that
/// dropped the directories would clear the record, as the same call with no
/// directory does.
#[test]
fn a_release_that_names_its_volume_consults_the_other_owners_it_was_given() {
    let fixture = Fixture::new(4096);
    let record = recorded(&fixture, Boot::Earlier);
    aged(&record);
    let other = fixture.root.join("owner-b");
    owner_dir(&other).expect("premise: another owner's directory");
    record_at(mappings_path(&other), fs::read(&record).unwrap())
        .expect("premise: its record of the same address");
    let binder = new_binder(&fixture);
    let peer = Binder {
        state_dir: other.clone(),
        ..new_binder(&fixture)
    };
    rewritten(&peer, |copy| copy.boot = LATER_BOOT.to_owned());
    let others = [other.clone()];
    let before = left(&fixture, &binder, &record, BDF);
    assert_eq!(
        ended(binder.release_expecting(&others, OTHER, false).0),
        Ended::OtherVolume {
            expected: OTHER.to_owned(),
            recorded: Some(VOLUME.to_owned()),
        },
        "another volume refuses ahead of the consult of the other owner"
    );
    assert_eq!(
        ended(binder.release_expecting(&others, VOLUME, false).0),
        Ended::Refused(format!(
            "OtherOwner {{ bdf: {BDF:?}, state_dir: {other:?} }}"
        )),
        "the recorded volume reaches the consult, which finds the other owner's record"
    );
    assert_eq!(
        left(&fixture, &binder, &record, BDF),
        before,
        "the record's entry, time and bytes, the kernel's logs and the controller"
    );
    assert_eq!(
        ended(binder.release_expecting(&[], VOLUME, false).0),
        Ended::Released(Released::Cleared {
            boot: BOOT.to_owned(),
        }),
        "control: with no other directory named, the same release clears the record"
    );
}

/// The planted release names a volume and compares none, as a caller that
/// drops the name does: under the held device lock it answers for the lock,
/// and the case's first assertion fails. The premise inside the planted call
/// holds the plant to that answer, with words of its own: a planted call
/// that ended in any other way fails there, ahead of the comparison, and the
/// case fails with it, since those words are not the ones the case expects.
#[test]
#[should_panic(expected = "a release that names another volume than its record's")]
fn negative_control_a_release_that_compares_no_volume_meets_the_held_device_lock() {
    another_volume_refuses_ahead_of_the_device_locks(|binder, _| {
        let planted = binder.release_kept(&[]).0;
        let locked = matches!(
            &planted,
            Err(BindError::Lock(held)) if held.kind() == io::ErrorKind::WouldBlock
        );
        assert!(
            locked,
            "premise of the control: the planted release ends at the held device lock, and it ended \
             as {planted:?}"
        );
        planted
    });
}

/// A record of an ENI alone names no volume, so a release that names one
/// refuses it ahead of the ENI's device lock, which another holder has, and
/// leaves the ENI on `vfio-pci`. The refusal names the expected volume in
/// its `vol-` form, and a name that is no volume ID as given: an
/// implementation that compares two absent IDs as equal would pass that
/// name. The same record is one that a release with no volume named
/// restores.
#[test]
fn a_release_that_names_a_volume_refuses_a_record_of_an_interface_alone() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind of the ENI alone");
    let record = mappings_path(&fixture.state_dir());
    aged(&record);
    let held = fixture.lock_device(ENI_BDF);
    let before = left(&fixture, &binder, &record, ENI_BDF);
    let rows = [
        (VOLUME, VOLUME),
        (OTHER_BARE, OTHER),
        ("volume-1", "volume-1"),
    ];
    for (named, expected) in rows {
        assert_eq!(
            ended(binder.release_expecting(&[], named, false).0),
            Ended::OtherVolume {
                expected: expected.to_owned(),
                recorded: None,
            },
            "{named}: a release that names a volume, over a record of an ENI alone"
        );
    }
    assert_eq!(
        left(&fixture, &binder, &record, ENI_BDF),
        before,
        "the record's entry, time and bytes, the kernel's logs and the ENI"
    );
    assert_eq!(
        ended(binder.release_kept(&[]).0),
        Ended::Locked,
        "control: a release that names no volume meets the held lock"
    );
    drop(held);
    assert_eq!(
        ended(binder.release_kept(&[]).0),
        Ended::Released(Released::Restored),
        "control: a release that names no volume restores the same record"
    );
}

/// Each row's record fails a check that every release makes ahead of the
/// comparison, and its call names [`OTHER`]: the refusal is that check's and
/// not `OtherVolume`, with the record, the kernel's logs and the controller
/// as they stood. An implementation that compares the volume first answers
/// `OtherVolume` for a record of another host.
#[test]
fn the_named_volume_is_compared_behind_the_checks_of_the_record_s_instance_and_boot() {
    type Fault = fn(&Fixture, &Binder<FakeKernel>);
    let rows: [(&str, Boot, Fault, &str); 3] = [
        (
            "a record of another instance",
            Boot::Running,
            |_, binder| {
                rewritten(binder, |record| {
                    record.instance = "i-0fffffffffffffff0".into()
                })
            },
            "Mappings(Instance)",
        ),
        (
            "a record of an earlier boot whose boot ID is in capitals",
            Boot::Earlier,
            |_, binder| rewritten(binder, |record| record.boot = BOOT.to_uppercase()),
            "Mappings(Boot)",
        ),
        (
            "the host's boot ID under a mount",
            Boot::Running,
            |fixture, _| {
                fixture.mounts(
                    "/dev/nvme0n1p1 / xfs rw 0 0\n\
                     sysfs /sys sysfs rw 0 0\n\
                     tmpfs /proc/sys/kernel/random/boot_id tmpfs rw 0 0\n",
                )
            },
            "Host",
        ),
    ];
    for (name, boot, fault, refusal) in rows {
        let fixture = Fixture::new(4096);
        let record = recorded(&fixture, boot);
        let binder = new_binder(&fixture);
        fault(&fixture, &binder);
        aged(&record);
        let before = left(&fixture, &binder, &record, BDF);
        assert_eq!(
            ended(binder.release_expecting(&[], OTHER, false).0),
            Ended::Refused(refusal.to_owned()),
            "{name}"
        );
        assert_eq!(
            left(&fixture, &binder, &record, BDF),
            before,
            "{name}: the record's entry, time and bytes, the kernel's logs and the controller"
        );
    }
}

/// The volume is compared with the record that the release read under the owner lock, ahead of the
/// write-combining check. A record of [`VOLUME`] stands when each call starts, and ahead of the locked
/// read a record of [`OTHER`] whose manifest names another kernel takes its name. Naming [`VOLUME`]
/// refuses as `OtherVolume` with the volume of the record that took the name; naming [`OTHER`] passes
/// the comparison and refuses for the manifest, which shows that the record's manifest fails its check.
/// Both leave that record's entry, time and bytes, the kernel's logs and the controller as they stood.
/// A release that compared a read of the record's path made ahead of the lock would pass [`VOLUME`]
/// to the manifest's check, and one that compared behind that check would answer for the manifest
/// under either name.
#[test]
fn the_named_volume_is_compared_with_the_locked_record_ahead_of_the_write_combining_check() {
    let rows = [
        (
            VOLUME,
            Ended::OtherVolume {
                expected: VOLUME.to_owned(),
                recorded: Some(OTHER.to_owned()),
            },
        ),
        (OTHER, Ended::Refused("Wc(Kernel)".to_owned())),
    ];
    for (named, expected) in rows {
        let fixture = Fixture::new(4096);
        let record = recorded(&fixture, Boot::Running);
        let binder = new_binder(&fixture);
        let own = fs::read(&record).unwrap();
        rewritten(&binder, |other| {
            let controller = other.nvme.as_mut().expect("premise: a controller's record");
            controller.volume = OTHER.to_owned();
            other.wc.kernel = "6.1.0-another".into();
        });
        let beside = fixture.root.join("beside");
        fs::rename(&record, &beside).expect("premise: the other record, beside the directory");
        aged(&beside);
        record_at(&record, &own).expect("premise: the record of the volume, back under its name");
        let laid = standing(&beside);
        let before = (kernel_logs(&binder), observed(&fixture, BDF));
        let (at, from) = (record.clone(), beside.clone());
        let lay = ahead_of("readRecord", move || fs::rename(&from, &at).unwrap());
        let refused = ended(binder.release_expecting(&[], named, false).0);
        drop(lay);
        assert!(
            !beside.exists(),
            "{named}: premise: the other record took the name ahead of the locked read"
        );
        assert_eq!(
            refused, expected,
            "{named}: a release that names a volume, over a record of another volume whose manifest \
             fails, laid ahead of the locked read"
        );
        assert_eq!(
            (
                standing(&record),
                kernel_logs(&binder),
                observed(&fixture, BDF)
            ),
            (laid, before.0, before.1),
            "{named}: the laid record's entry, time and bytes, the kernel's logs and the controller"
        );
    }
}

/// A state directory that holds no record gives a release that names a
/// volume nothing to compare. `release_expecting` refuses there with the
/// read's `NotFound`, in either form of the ID, and the fake kernel's logs
/// stay empty; `release_found`, the entry of a release that names none,
/// answers `Ok(None)` over the same directory, and no record stands behind
/// the calls. An entry that read an absent record as one that names no
/// volume would answer `OtherVolume`, and one that answered a named release
/// as `release_found` does would report no refusal where it compared no
/// volume.
#[test]
fn a_release_that_names_a_volume_refuses_a_directory_that_holds_no_record() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let not_found = |ended: Result<Released, BindError>| match ended {
        Err(BindError::Mappings(MappingsError::Io(error))) => Ok(error.kind()),
        other => Err(other.map_err(|refused| refused.to_string())),
    };
    for named in [VOLUME, OTHER_BARE] {
        assert_eq!(
            not_found(binder.release_expecting(&[], named, false).0),
            Ok(io::ErrorKind::NotFound),
            "{named}: a release that names a volume, over a directory with no record"
        );
    }
    assert_eq!(kernel_logs(&binder), [0; 4], "the refusals' kernel logs");
    let found = binder.release_found(&[]).0;
    assert!(
        matches!(found, Ok(None)),
        "control: a release that names none finds no record there: {found:?}"
    );
    assert!(!mappings_path(&fixture.state_dir()).exists());
}
