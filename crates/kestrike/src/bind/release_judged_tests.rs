//! A release acts on the record, the directory and the function that it judged.
//!
//! Each case puts another entry at a name between the release's judgment of what stood there and its act, and
//! reads what the other entry holds behind the release. No case binds a volume, so no process walk runs.

use std::cell::Cell;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use super::binder::{BindError, Binder, OtherRecord, Released, mappings_path};
use super::binder_tests::{
    CONTROLLER, EARLIER_BOOT, LATER_BOOT, SECONDARY_BDF, aged, bind_eni, exchanged, kernel_logs,
    new_binder, observed,
};
use super::configfs_pin_tests::{
    MOUNT_FAILED, NO_MOUNT, in_a_copy, mount_code, own_user_namespace,
};
use super::fixture::{
    BDF, BOOT, ENI, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, not_run, owner_dir,
    record_at, run_body,
};
use super::held_directory::{MOUNTED, Misplaced, PINNED};
use super::host::SysfsKernel;
use super::lock::LOCK_NAME;
use super::mappings::{Mappings, MappingsError, Unconfirmed};
use super::release_identity_tests::{OTHER_BDF, OTHER_SERIAL, OTHER_VOLUME, on_nvme_as_another};
use super::replay_control::ahead_of;

/// The entries of `directory` by name, each with its inode and, for a file, its bytes. An entry that does not
/// read fails the case, so a listing that a case compares is the whole directory.
fn entries(directory: &Path) -> Vec<(String, u64, Option<Vec<u8>>)> {
    let listed = fs::read_dir(directory).unwrap().map(|entry| {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let meta = entry.metadata().unwrap();
        let bytes = meta.is_file().then(|| fs::read(entry.path()).unwrap());
        (name, meta.ino(), bytes)
    });
    let mut listed: Vec<_> = listed.collect();
    listed.sort();
    listed
}

/// The text of the file at `path`, or `None` where the path names no entry. Every other failure of the read
/// fails the case, so `None` is an absence and nothing else.
fn text_at(path: &Path) -> Option<String> {
    match fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => None,
        Err(unread) => panic!("{}: {unread}", path.display()),
    }
}

/// A bind of the fixture's ENI alone, with the path and the text of its record.
fn interface() -> (Fixture, Binder<FakeKernel>, PathBuf, String) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind of the ENI alone");
    let record = mappings_path(&fixture.state_dir());
    let text = fs::read_to_string(&record).unwrap();
    (fixture, binder, record, text)
}

/// REMOVES-READ: another record takes the record's name behind the release's locked read. The release restores
/// its device and refuses at its `mappings` step. The other record stands at the name with its inode and its
/// bytes, and the directory holds no further entry and no other change.
///
/// The other record arrives behind the read's pin in the first two rows, which a removal by the name takes with
/// it. In the last two it arrives behind the removal's look at the name, ahead of its move, which a removal that
/// looks and then unlinks the name takes with it. Each arrival runs once with other bytes and once with the
/// bytes of the record that was read in another inode, which a removal that compares the bytes takes with it.
#[test]
fn a_record_put_in_place_behind_the_locked_read_stays_and_the_release_refuses() {
    let rows = ["the read's pin", "the removal's look"];
    for (behind, same) in rows.into_iter().flat_map(|row| [(row, false), (row, true)]) {
        let row = format!("{behind}, the same bytes {same}");
        let (fixture, binder, record, text) = interface();
        let other = fixture.root.join("other-record");
        let bytes = match same {
            true => text.clone(),
            false => text.replace(BOOT, LATER_BOOT),
        };
        record_at(&other, &bytes).unwrap();
        let inode = fs::metadata(&other).unwrap().ino();
        let read = fs::metadata(&record).unwrap().ino();
        assert_ne!(inode, read, "premise: another inode, {row}");
        let mut expected = entries(&fixture.state_dir());
        for entry in expected.iter_mut().filter(|entry| entry.0 == "mappings") {
            *entry = (
                "mappings".to_owned(),
                inode,
                Some(bytes.clone().into_bytes()),
            );
        }
        let (from, to) = (other.clone(), record.clone());
        let put = move || fs::rename(&from, &to).unwrap();
        let ahead = match behind {
            "the read's pin" => ahead_of("readRecord", || PINNED.set(Some(Box::new(put)))),
            _ => ahead_of("recordMove", put),
        };
        let released = binder.release(&[]);
        drop(ahead);
        let cause = match released {
            Err(BindError::Step {
                step: "mappings",
                error: Some(error),
                ..
            }) => Unconfirmed::of(&error),
            other => panic!("{row}: a release over another record than it read: {other:?}"),
        };
        assert_eq!(cause, Some(Unconfirmed::Displaced), "{row}");
        assert_eq!(
            text_at(&other),
            None,
            "premise: the other record moved, {row}"
        );
        assert_eq!(
            entries(&fixture.state_dir()),
            expected,
            "{row}: the whole directory"
        );
        assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
    }
}

/// REMOVES-READ: a removal that ended between its move and its unlink leaves the record at the displaced name. The
/// next bind of the directory refuses as over a record that stands, and the next release restores the record's
/// device and removes it, so neither takes the directory for one that holds no record.
///
/// Where an entry stands at each of the two names, neither moves: the release restores its device, refuses at its
/// removal and leaves both, since it can show of neither that nothing needs it.
#[test]
fn a_record_that_an_ended_removal_set_aside_is_the_record_of_the_next_bind_and_release() {
    let (fixture, binder, record, text) = interface();
    let aside = record.with_file_name("mappings.displaced");
    let stands = || [&record, &aside].map(|path| text_at(path));
    fs::rename(&record, &aside).unwrap();
    let bound = bind_eni(&binder, None, &FakeMetadata::new());
    assert!(
        matches!(bound, Err(BindError::AlreadyBound { .. })),
        "a bind beside a record set aside: {bound:?}"
    );
    assert_eq!(stands(), [Some(text.clone()), None], "behind the bind");
    fs::write(&aside, "another entry").unwrap();
    let refused = binder.release(&[]);
    assert!(
        matches!(
            &refused,
            Err(BindError::Step { step: "mappings", error: Some(error), .. })
                if error.kind() == io::ErrorKind::AlreadyExists
        ),
        "a release beside an entry at the displaced name: {refused:?}"
    );
    let both = [Some(text), Some("another entry".to_owned())];
    assert_eq!(stands(), both, "behind the refused release");
    fs::rename(&record, &aside).unwrap();
    let released = binder.release_found(&[]).0;
    assert!(
        matches!(released, Ok(Some(Released::Restored))),
        "a release beside a record set aside: {released:?}"
    );
    assert_eq!(stands(), [None, None], "behind the release");
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

/// REMOVES-READ, for a look that moves nothing: a record that an ended removal left at the displaced name, with no
/// entry at the record's name, is still its directory's record. Another owner's record of the running boot names
/// the release's own device, and the release refuses over it with `OtherOwner` ahead of every driver write,
/// whether that record stands at its name or at its displaced name. Both directories keep their entries, and a
/// read of the other directory that holds no lock returns the record at either name.
///
/// A look that goes by the record's name alone takes the other directory for one that holds no record, and the
/// release restores the device that the other record names. The last row removes the lock file beside a record
/// set aside: a release that names no record still finds and releases it, where a look at the lock file and the
/// record's name alone answers that the directory holds nothing to release.
#[test]
fn a_record_that_an_ended_removal_set_aside_is_its_owner_s_record_to_a_look_that_moves_nothing() {
    for name in ["mappings", "mappings.displaced"] {
        let (fixture, binder, record, text) = interface();
        let beside = fixture.root.join("beside");
        owner_dir(&beside).unwrap();
        record_at(beside.join(name), &text).unwrap();
        let standing = || {
            let directories = [fixture.state_dir(), beside.clone()];
            (kernel_logs(&binder), directories.map(|dir| entries(&dir)))
        };
        let before = standing();
        let released = binder.release(std::slice::from_ref(&beside));
        assert!(
            matches!(
                &released,
                Err(BindError::OtherOwner { bdf, state_dir, record: OtherRecord::Running })
                    if bdf == ENI_BDF && *state_dir == beside
            ),
            "a release beside another owner's record of its device at {name}: {released:?}"
        );
        assert_eq!(
            standing(),
            before,
            "{name}: the driver writes and both directories"
        );
        let read = Mappings::ruled_at(&beside).map(|read| read.first_bdf().to_owned());
        assert_eq!(
            read.ok().as_deref(),
            Some(ENI_BDF),
            "{name}: a read with no lock"
        );
        assert_eq!(fs::read_to_string(&record).unwrap(), text, "{name}");
    }
    let (fixture, binder, record, _) = interface();
    fs::rename(&record, record.with_file_name("mappings.displaced")).unwrap();
    fs::remove_file(fixture.state_dir().join(LOCK_NAME)).unwrap();
    let released = binder.release_found(&[]).0;
    assert!(
        matches!(released, Ok(Some(Released::Restored))),
        "a release of a directory with a record set aside and no lock file: {released:?}"
    );
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

/// Another PCI function takes the recorded address between the release's last comparison of the address with the
/// function it holds and the open of `driver_override`. The other function's override keeps its bytes, the write
/// reaches the function that the release held, and the release refuses with its record kept.
///
/// The controller is back on `nvme`, so the override is the release's one write. In the first row the other
/// function has an override of its own, which the closing read refuses. In the second it shows all that the
/// closing read asks for, and the comparison behind that read refuses it. The kernel is the shipped one: it opens
/// the file through the function's directory, where a kernel that judges a write by its path goes by the address.
#[test]
fn a_function_exchanged_behind_the_last_comparison_keeps_its_override_and_the_release_refuses() {
    for (stated, expected) in [("pci-stub", "restore"), ("(null)", "changed")] {
        let fixture = Fixture::new(4096);
        let (record, bytes, _) = on_nvme_as_another(&fixture, true);
        let binder = Binder {
            host: fixture.host.clone(),
            kernel: SysfsKernel,
            state_dir: fixture.state_dir(),
        };
        let (root, host) = (fixture.root.clone(), fixture.host.clone());
        let ahead = ahead_of("controlOpen", move || {
            exchanged(&root, &host, CONTROLLER, ("nvme", stated));
        });
        let released = binder.release(&[]);
        drop(ahead);
        let stands = |function: PathBuf| fs::read_to_string(function.join("driver_override")).ok();
        let overrides = (
            stands(fixture.host.pci(BDF)),
            stands(fixture.root.join("left")),
        );
        assert_eq!(
            overrides,
            (Some(format!("{stated}\n")), Some("\n".to_owned())),
            "{stated}: the override of (the function at the address, the one the release held)"
        );
        let refused = match &released {
            Err(BindError::Step {
                step, error: None, ..
            }) => *step,
            Err(BindError::Changed) => "changed",
            other => panic!("{stated}: a release whose function left its address: {other:?}"),
        };
        assert_eq!(refused, expected, "{stated}");
        assert_eq!(fs::read(&record).unwrap(), bytes, "{stated}");
    }
}

/// The state directory of another owner whose record names another interface than `text` does, and the list of
/// other owners that holds it.
fn beside(fixture: &Fixture, text: &str) -> (PathBuf, [PathBuf; 1]) {
    let beside = fixture.root.join("beside");
    owner_dir(&beside).unwrap();
    let other = text
        .replace(ENI_BDF, SECONDARY_BDF)
        .replace(ENI, "eni-0fedcba9876543210");
    record_at(mappings_path(&beside), &other).unwrap();
    (beside.clone(), [beside])
}

/// A release refuses a record that is not shown to stand on its directory's own mount, as a file bound over the
/// name does not, ahead of every driver write and with its own record kept, whether the record is the release's
/// own or another owner's.
///
/// The two mount IDs are scripted for the one comparison of the record's pin, so the case runs where the host
/// refuses a mount. A release that compares no mount for the record restores its device. A bound file in the two
/// places is the subject of [`a_record_bound_over_the_name_refuses_the_release_ahead_of_every_write`].
#[test]
fn a_record_on_another_mount_than_its_directory_refuses_the_release_ahead_of_every_write() {
    let (mut seen, mut expected) = (Vec::new(), Vec::new());
    for step in ["readRecord", "consultRead"] {
        let (fixture, binder, _, text) = interface();
        let (_, others) = beside(&fixture, &text);
        let before = (kernel_logs(&binder), entries(&fixture.state_dir()));
        let ahead = ahead_of(step, || {
            PINNED.set(Some(Box::new(|| {
                MOUNTED.set(Some((7, 3)));
                PINNED.set(Some(Box::new(|| MOUNTED.set(None))));
            })));
        });
        let released = binder.release(&others);
        drop(ahead);
        PINNED.set(None);
        let told = match &released {
            Err(BindError::Mappings(MappingsError::Io(error))) => {
                format!("{:?}: {error}", error.kind())
            }
            other => format!("{other:?}"),
        };
        let after = (kernel_logs(&binder), entries(&fixture.state_dir()));
        seen.push((step, told, after == before));
        let refused = "InvalidData: the file mappings stands on another mount (mount ID 7) than its \
                       directory (mount ID 3)";
        expected.push((step, refused.to_owned(), true));
    }
    assert_eq!(
        seen, expected,
        "each (step of the read, the refusal, nothing changed)"
    );
}

/// The copy's exit code for a release that did not refuse the bound record for its mount, and for one that
/// refused it behind a write, a command or an open of a group file.
const PASSED: i32 = 30;
const WROTE: i32 = 31;

/// Runs in a copy, in a user namespace and a mount namespace of its own: binds `source` over `over` and releases.
fn released_over_a_bound_record(
    (source, over): (&Path, &Path),
    binder: &Binder<FakeKernel>,
    others: &[PathBuf],
) -> i32 {
    if own_user_namespace(libc::CLONE_NEWNS).is_err() {
        return NO_MOUNT;
    }
    if let Err(refused) = mount_code(source, over, c"", libc::MS_BIND) {
        return refused;
    }
    let before = kernel_logs(binder);
    let released = binder.release(others);
    let refused = match &released {
        Err(BindError::Mappings(MappingsError::Io(error))) => {
            matches!(Misplaced::of(error), Some(Misplaced::OtherMount { .. }))
        }
        _ => false,
    };
    match (refused, kernel_logs(binder) == before) {
        (true, true) => 0,
        (true, false) => WROTE,
        (false, _) => PASSED,
    }
}

/// The refusal of [`a_record_on_another_mount_than_its_directory_refuses_the_release_ahead_of_every_write`] over a
/// real mount. A valid record, a copy of the one that stands, is bound over the release's own record and then
/// over another owner's. The release refuses ahead of every driver write, and behind the mount's end the
/// directory and the device stand as they stood. A release that reads the bound record restores the device and
/// then fails at the record's removal, since the kernel moves and unlinks no mount point.
#[test]
fn a_record_bound_over_the_name_refuses_the_release_ahead_of_every_write() {
    run_body(
        "bind::release_judged_tests::a_record_bound_over_the_name_refuses_the_release_ahead_of_every_write",
        Duration::from_secs(120),
        || {
            for own in [true, false] {
                let (fixture, binder, record, text) = interface();
                let (beside, others) = beside(&fixture, &text);
                let (source, over) = match own {
                    true => (fixture.root.join("bound"), record.clone()),
                    false => (fixture.root.join("bound"), mappings_path(&beside)),
                };
                fs::copy(&over, &source).unwrap();
                let before = (entries(&fixture.state_dir()), observed(&fixture, ENI_BDF));
                let ended =
                    in_a_copy(|| released_over_a_bound_record((&source, &over), &binder, &others));
                let after = (entries(&fixture.state_dir()), observed(&fixture, ENI_BDF));
                match ended {
                    0 => {}
                    NO_MOUNT => {
                        return not_run("this host refuses a mount in a user and mount namespace");
                    }
                    MOUNT_FAILED => {
                        panic!("premise: a mount fails with an error other than a refusal")
                    }
                    PASSED => panic!("own {own}: a release reads the record bound over the name"),
                    WROTE => panic!("own {own}: the refusal stands behind a write"),
                    code => panic!("the copy exited {code}"),
                }
                assert_eq!(after, before, "own {own}: the directory and the device");
            }
        },
    );
}

/// Runs `act` behind the open of the serial or model file that is the `count`th one a look reads from here on.
fn at_the_read(count: usize, act: Box<dyn FnOnce()>) {
    std::mem::forget(ahead_of("identityField", move || match count {
        0 | 1 => act(),
        _ => at_the_read(count - 1, act),
    }));
}

/// The class name that shows the recorded serial passes to another controller between the read of the serial and
/// the read of the address: the recorded volume's controller stands at another address, and the one that takes
/// its name stands at the recorded address, where another owner's record of an earlier boot names it. The look
/// then pairs the recorded serial with the recorded address, and no controller shows both.
///
/// The release reads the serial once more on the function at the address and refuses over the other owner's
/// record. No driver file is written, and both records stay. A release that takes the pair as it is passes over
/// the other record and writes to that owner's controller. The record states no mark, so nothing else tells the
/// function. The name changes hands once the look has opened the serial of every controller, and a look reads the
/// address of none ahead of that.
#[test]
fn a_class_name_that_changes_hands_between_the_serial_and_the_address_shows_no_recorded_controller()
{
    let fixture = Fixture::new(4096);
    let (record, bytes, serial) = on_nvme_as_another(&fixture, false);
    let class = fixture.host.sys.join("class/nvme");
    let taken = fs::read(class.join("nvme1/serial")).unwrap();
    fixture.controller("nvme7", OTHER_BDF, serial.trim(), 4096);
    let beside = fixture.root.join("beside");
    owner_dir(&beside).unwrap();
    let older = String::from_utf8(bytes.clone())
        .unwrap()
        .replace(BOOT, EARLIER_BOOT)
        .replace(serial.trim(), OTHER_SERIAL)
        .replace(VOLUME, OTHER_VOLUME);
    record_at(mappings_path(&beside), &older).unwrap();
    let binder = new_binder(&fixture);
    let before = (kernel_logs(&binder), entries(&beside));
    let (function, moved) = (fixture.host.pci(BDF), fixture.root.join("taken-serial"));
    let controllers = fs::read_dir(&class).unwrap().count();
    let changed = Rc::new(Cell::new(false));
    let told = Rc::clone(&changed);
    let change = move || {
        let entry = class.join("nvme7");
        fs::write(&moved, &taken).unwrap();
        fs::rename(&moved, entry.join("serial")).unwrap();
        fs::remove_file(entry.join("device")).unwrap();
        symlink(&function, entry.join("device")).unwrap();
        fs::remove_dir_all(class.join("nvme1")).unwrap();
        told.set(true);
    };
    let ahead = ahead_of("consultRead", move || {
        at_the_read(controllers, Box::new(change))
    });
    let released = binder.release(std::slice::from_ref(&beside));
    drop(ahead);
    assert!(changed.get(), "premise: the class name changed hands");
    assert!(
        matches!(
            &released,
            Err(BindError::OtherOwner { bdf, state_dir, record: OtherRecord::Unheld { .. } })
                if bdf == BDF && *state_dir == beside
        ),
        "a release over a device that another owner's record names: {released:?}"
    );
    assert_eq!((kernel_logs(&binder), entries(&beside)), before);
    assert_eq!(fs::read(&record).unwrap(), bytes);
}

/// The look at another owner's older record holds the recorded controller to the serial under which the look
/// over every controller found it, and reads the serial once more on the function at the recorded address. The
/// record states another serial than the one that follows from its volume. The look finds the controller at the
/// recorded address under the volume's serial, and the function states the record's serial at the second read.
/// No controller showed the recorded serial to the look, so the release refuses over the other owner's record.
/// No driver file is written, and both records stay.
///
/// A release that asks the second read alone passes over the other record and restores.
#[test]
fn a_controller_found_under_another_serial_than_the_recorded_one_shows_no_recorded_controller() {
    let fixture = Fixture::new(4096);
    let (record, bytes, serial) = on_nvme_as_another(&fixture, false);
    let text = String::from_utf8(bytes).unwrap();
    let field = format!("nvme.serial={}\n", serial.trim());
    assert!(text.contains(&field), "premise: the record's serial");
    let stated = "vol0a1b2c3d4e5f60718";
    let crafted = text.replace(&field, &format!("nvme.serial={stated}\n"));
    fs::write(&record, &crafted).unwrap();
    aged(&record);
    let shown = fixture.host.sys.join("class/nvme/nvme1/serial");
    fs::write(&shown, &serial).unwrap();
    let beside = fixture.root.join("beside");
    owner_dir(&beside).unwrap();
    let older = text
        .replace(BOOT, EARLIER_BOOT)
        .replace(serial.trim(), OTHER_SERIAL)
        .replace(VOLUME, OTHER_VOLUME);
    record_at(mappings_path(&beside), &older).unwrap();
    let binder = new_binder(&fixture);
    let before = (kernel_logs(&binder), entries(&beside));
    let ahead = ahead_of("serialRead", move || {
        fs::write(&shown, format!("{stated:<20}\n")).unwrap();
    });
    let released = binder.release(std::slice::from_ref(&beside));
    drop(ahead);
    assert!(
        matches!(
            &released,
            Err(BindError::OtherOwner { bdf, state_dir, record: OtherRecord::Unheld { .. } })
                if bdf == BDF && *state_dir == beside
        ),
        "a release over a device that another owner's record names: {released:?}"
    );
    assert_eq!((kernel_logs(&binder), entries(&beside)), before);
    assert_eq!(fs::read_to_string(&record).unwrap(), crafted);
}
