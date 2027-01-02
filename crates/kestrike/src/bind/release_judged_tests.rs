//! A release acts on the record, the directory and the function that it judged.
//!
//! Most cases put another entry at a name between the release's judgment of what stood there and its act, and
//! read what the other entry holds behind the release. The others start from a state that an ended removal or a
//! mount left: a record at the removal's own name, an entry at a record's displaced name, a record on another
//! mount. No case binds a volume, so no process walk runs.

use std::cell::Cell;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use super::binder::{BindError, Binder, OtherRecord, Released, Unruled, mappings_path};
use super::binder_tests::{
    CONTROLLER, EARLIER_BOOT, LATER_BOOT, SECONDARY_BDF, aged, bind_eni, exchanged, kernel_logs,
    new_binder, observed,
};
use super::configfs_pin_tests::{
    MOUNT_FAILED, NO_MOUNT, in_a_copy, mount_code, own_user_namespace,
};
use super::fixture::{
    BDF, BOOT, ENI, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, in_own_working_directory,
    not_run, owner_dir, record_at, run_body,
};
use super::held_directory::{MOUNTED, Misplaced, PINNED};
use super::host::SysfsKernel;
use super::lock::{DeviceLock, LOCK_NAME, OwnerLock};
use super::mappings::{Mappings, MappingsError, Unconfirmed};
use super::record_step::{RecordStep, Scripted, scripted_run};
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

/// The text of the file at `path`, or `None` where the path names no entry. The absence is read from the entry
/// itself, with no link followed, so a link that leads nowhere is an entry and fails the case. Every other
/// failure of the look or of the read fails the case, so `None` is an absence and nothing else.
fn text_at(path: &Path) -> Option<String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Some(fs::read_to_string(path).unwrap_or_else(|unread| {
            panic!("{}: {unread}", path.display());
        })),
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => None,
        Err(unread) => panic!("{}: {unread}", path.display()),
    }
}

/// The removal's own name of the record of a state directory.
const REMOVING: &str = "mappings.removing";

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

/// REMOVES-READ, what the removal shows: a file takes the removal's own name between the removal's last look at
/// it and its unlink, and the file that was read leaves that name. The unlink takes the other file, since the
/// kernel unlinks by a name. The held file's count of links is then what it was, so the release refuses at its
/// `mappings` step with a text that names the name and says that the count does not show the file that was read
/// to be the one that lost its name. It does not answer that it released. The file that was read stands where
/// the case moved it, with its inode and its bytes.
///
/// A removal that unlinks behind its look and reads no count answers that it released. The other file has the
/// bytes of the record in the second row, where a removal that compares bytes would find nothing to tell.
#[test]
fn a_removal_that_unlinks_another_file_than_the_one_read_refuses_and_says_so() {
    for same in [false, true] {
        let (fixture, binder, record, text) = interface();
        let aside = record.with_file_name(REMOVING);
        let [other, kept] = ["other-file", "read-record"].map(|name| fixture.root.join(name));
        let bytes = match same {
            true => text.clone(),
            false => text.replace(BOOT, LATER_BOOT),
        };
        record_at(&other, &bytes).unwrap();
        let read = fs::metadata(&record).unwrap().ino();
        let (from, at, to) = (other.clone(), aside.clone(), kept.clone());
        let ahead = ahead_of("recordUnlink", move || {
            fs::rename(&at, &to).unwrap();
            fs::rename(&from, &at).unwrap();
        });
        let released = binder.release(&[]);
        drop(ahead);
        let told = match &released {
            Err(BindError::Step {
                step: "mappings",
                error: Some(error),
                ..
            }) => error.to_string(),
            other => panic!(
                "the same bytes {same}: a release whose removal unlinked another file than it read: {other:?}"
            ),
        };
        let said = [
            "\"mappings.removing\"",
            "the removal unlinked an entry at its own name",
            "does not show",
            "this release restored each recorded device ahead of the removal",
        ];
        assert!(
            said.iter().all(|words| told.contains(words)),
            "the same bytes {same}: the name, that an unlink ran, what the count shows and what the \
             release did to the devices: {told}"
        );
        assert_eq!(
            (fs::metadata(&kept).unwrap().ino(), text_at(&kept)),
            (read, Some(text)),
            "the same bytes {same}: the file that was read, where the case moved it"
        );
        assert_eq!(
            [text_at(&record), text_at(&aside), text_at(&other)],
            [None, None, None],
            "the same bytes {same}: the record's name, the removal's name and the other file's first name"
        );
        assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
    }
}

/// REMOVES-READ: a removal that ended between its move and its unlink leaves the record at the removal's own name,
/// `mappings.removing`. The next bind of the directory refuses as over a record that stands, and the next release
/// restores the record's device and removes it, so neither takes the directory for one that holds no record.
///
/// Where an entry stands at each of the two names, neither moves: the release refuses at its `mappings` step ahead
/// of its first act on a device and leaves both, since it can show of neither that nothing needs it.
#[test]
fn a_record_that_an_ended_removal_set_aside_is_the_record_of_the_next_bind_and_release() {
    let (fixture, binder, record, text) = interface();
    let aside = record.with_file_name(REMOVING);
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
                    && error.to_string().contains("\"mappings.removing\"")
        ),
        "a release beside an entry at the removal's name: {refused:?}"
    );
    let both = [Some(text), Some("another entry".to_owned())];
    assert_eq!(stands(), both, "behind the refused release");
    assert_ne!(
        observed(&fixture, ENI_BDF).0.as_deref(),
        Some("ena"),
        "the refused release restored no device"
    );
    fs::rename(&record, &aside).unwrap();
    let released = binder.release_found(&[]).0;
    assert!(
        matches!(released, Ok(Some(Released::Restored))),
        "a release beside a record set aside: {released:?}"
    );
    assert_eq!(stands(), [None, None], "behind the release");
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

/// `mappings.displaced` is the name of the entry that a record write displaced, and no name of a removal. A record
/// of the directory's own device that stands there, beside no entry at `mappings`, is the directory's record to
/// no release, no bind and no read, and it holds no release up: a release that names no record answers that
/// there is nothing to release, with a lock file and with none, one that is held to a record refuses over the
/// absent one, a bind is not refused as over a record that stands, a read with no lock finds no record, and
/// another owner's release passes the directory over. The entry keeps its name, its inode and its bytes through
/// all of them.
///
/// A recovery that takes an entry from that name releases the record in the first row, and a vacancy that looks
/// at that name makes a lock file in the second.
#[test]
fn an_entry_at_a_record_s_displaced_name_is_no_record_of_its_directory() {
    for lock_file in [true, false] {
        let (fixture, binder, record, text) = interface();
        let displaced = record.with_file_name("mappings.displaced");
        let inode = fs::metadata(&record).unwrap().ino();
        fs::rename(&record, &displaced).unwrap();
        if !lock_file {
            fs::remove_file(fixture.state_dir().join(LOCK_NAME)).unwrap();
        }
        let before = entries(&fixture.state_dir());
        let found = binder.release_found(&[]).0;
        assert!(
            matches!(found, Ok(None)),
            "a lock file {lock_file}: a release that names no record: {found:?}"
        );
        assert_eq!(
            entries(&fixture.state_dir()),
            before,
            "a lock file {lock_file}: behind the release that names no record"
        );
        let absent = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
        let held = binder.release(&[]);
        assert!(
            matches!(&held, Err(BindError::Mappings(MappingsError::Io(error))) if absent(error)),
            "a lock file {lock_file}: a release that is held to a record: {held:?}"
        );
        let read = Mappings::ruled_at(&fixture.state_dir());
        assert!(
            matches!(&read, Err(MappingsError::Io(error)) if absent(error)),
            "a lock file {lock_file}: a read with no lock: {read:?}"
        );
        let bound = bind_eni(&binder, None, &FakeMetadata::new()).map(drop);
        assert_eq!(
            format!("{bound:?}"),
            "Err(Eni(NotEna))",
            "a lock file {lock_file}: premise: the bind ends at its device, which the entry's bind moved"
        );
        let kept: Vec<_> = entries(&fixture.state_dir())
            .into_iter()
            .filter(|entry| entry.0.starts_with("mappings"))
            .collect();
        assert_eq!(
            kept,
            [(
                "mappings.displaced".to_owned(),
                inode,
                Some(text.clone().into_bytes())
            )],
            "a lock file {lock_file}: the directory's entries under the record's name and its suffixes"
        );
    }
    let (fixture, binder, record, text) = interface();
    let beside = fixture.root.join("beside");
    owner_dir(&beside).unwrap();
    record_at(beside.join("mappings.displaced"), &text).unwrap();
    let before = entries(&beside);
    let released = binder.release(std::slice::from_ref(&beside));
    assert!(
        released.is_ok(),
        "a release beside an entry at another owner's displaced name: {released:?}"
    );
    assert_eq!(entries(&beside), before, "the other owner's directory");
    assert_eq!(text_at(&record), None, "the release removed its record");
}

/// An entry stands at the removal's own name beside a record at `mappings`, as where a removal ended between its
/// move and its unlink and an earlier build then bound anew. The record at `mappings` is the directory's record:
/// a bind answers as over that record alone, a read with no lock returns it, and nothing moves. A release needs
/// the removal's name free to remove its record, so each of its forms refuses ahead of its first act on a
/// device, at its `mappings` step and with a text that names `mappings.removing`: no driver file is written, and
/// both entries keep their inodes and their bytes. The entry holds an older record in the first row and the
/// bytes of the record itself in another inode in the second.
///
/// A recovery that prefers or moves the entry changes the directory's record, and a release that first looks at
/// the removal's name in its removal restores its device and then cannot remove. The last row puts the entry
/// there behind the release's first look, ahead of the removal's move: the release has restored its device by
/// then, and refuses at its `mappings` step with both entries kept.
#[test]
fn a_record_beside_an_entry_that_an_ended_removal_left_binds_and_is_not_released() {
    let refused = |released: &Result<(), BindError>| {
        matches!(
            released,
            Err(BindError::Step { step: "mappings", error: Some(error), .. })
                if error.kind() == io::ErrorKind::AlreadyExists
                    && error.to_string().contains("\"mappings.removing\"")
        )
    };
    for same in [false, true] {
        let (fixture, binder, record, text) = interface();
        let aside = record.with_file_name(REMOVING);
        let older = match same {
            true => text.clone(),
            false => text.replace(BOOT, EARLIER_BOOT),
        };
        record_at(&aside, &older).unwrap();
        let standing = || {
            let device = observed(&fixture, ENI_BDF);
            (entries(&fixture.state_dir()), kernel_logs(&binder), device)
        };
        let before = standing();
        let bound = bind_eni(&binder, None, &FakeMetadata::new());
        assert!(
            matches!(bound, Err(BindError::AlreadyBound { .. })),
            "the same bytes {same}: a bind beside the two entries: {bound:?}"
        );
        let read = Mappings::ruled_at(&fixture.state_dir()).map(|read| read.boot.clone());
        assert_eq!(
            read.ok().as_deref(),
            Some(BOOT),
            "the same bytes {same}: a read with no lock"
        );
        for form in ["names no record", "is held to a record"] {
            let released = match form {
                "names no record" => binder.release_found(&[]).0.map(drop),
                _ => binder.release(&[]),
            };
            assert!(
                refused(&released),
                "the same bytes {same}: a release that {form}: {released:?}"
            );
            assert_eq!(
                standing(),
                before,
                "the same bytes {same}: behind a release that {form}: the directory, the driver writes and \
                 the device"
            );
        }
    }
    let (fixture, binder, record, text) = interface();
    let aside = record.with_file_name(REMOVING);
    let (at, older) = (aside.clone(), text.replace(BOOT, EARLIER_BOOT));
    let late = older.clone();
    let ahead = ahead_of("recordMove", move || record_at(&at, &late).unwrap());
    let released = binder.release(&[]);
    drop(ahead);
    assert!(
        refused(&released),
        "an entry that comes behind the first look: {released:?}"
    );
    assert_eq!(
        [text_at(&record), text_at(&aside)],
        [Some(text), Some(older)],
        "an entry that comes behind the first look: both entries"
    );
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

/// The recovery judges the entry at the removal's own name ahead of its move: a regular file that the directory's
/// rule of trust admits and that decodes as a record. An entry that fails the judgment stays at that name with
/// its inode, its mode and its bytes, no entry comes to stand at `mappings`, and a release and a bind each
/// refuse at their lock with a text that names `mappings.removing`.
///
/// A recovery that moves whatever stands at the name makes a text that is no record, a record that its group can
/// write, and a link the directory's record.
#[test]
fn an_entry_at_the_removal_s_name_that_fails_the_record_s_judgment_stays_and_refuses_by_that_name()
{
    use std::os::unix::fs::PermissionsExt;
    for row in ["no record", "writable by its group", "a link"] {
        let (fixture, binder, record, _) = interface();
        let aside = record.with_file_name(REMOVING);
        fs::rename(&record, &aside).unwrap();
        match row {
            "no record" => fs::write(&aside, "another entry").unwrap(),
            "writable by its group" => {
                fs::set_permissions(&aside, fs::Permissions::from_mode(0o620)).unwrap();
            }
            _ => {
                let target = fixture.root.join("linked-record");
                fs::rename(&aside, &target).unwrap();
                symlink(&target, &aside).unwrap();
            }
        }
        let standing = || {
            let meta = fs::symlink_metadata(&aside).unwrap();
            (entries(&fixture.state_dir()), meta.mode() & 0o7777)
        };
        let before = standing();
        let named = |error: &io::Error| error.to_string().contains("\"mappings.removing\"");
        let released = binder.release(&[]);
        assert!(
            matches!(&released, Err(BindError::Lock(error)) if named(error)),
            "{row}: a release: {released:?}"
        );
        let bound = bind_eni(&binder, None, &FakeMetadata::new());
        assert!(
            matches!(&bound, Err(BindError::Lock(error)) if named(error)),
            "{row}: a bind: {bound:?}"
        );
        assert_eq!(
            standing(),
            before,
            "{row}: the directory and the entry's mode"
        );
        assert_eq!(text_at(&record), None, "{row}: the record's name");
    }
}

/// REMOVES-READ, for a look that moves nothing: a record that an ended removal left at the removal's own name,
/// with no entry at the record's name, is still its directory's record. Another owner's record of the running
/// boot names the release's own device, and the release refuses over it with `OtherOwner` ahead of every driver
/// write, whether that record stands at its name or at the removal's name. Both directories keep their entries,
/// and a read of the other directory that holds no lock returns the record at either name.
///
/// A look that goes by the record's name alone takes the other directory for one that holds no record, and the
/// release restores the device that the other record names. The last row removes the lock file beside a record
/// set aside: a release that names no record still finds and releases it, where a look at the lock file and the
/// record's name alone answers that the directory holds nothing to release.
#[test]
fn a_record_that_an_ended_removal_set_aside_is_its_owner_s_record_to_a_look_that_moves_nothing() {
    for name in ["mappings", REMOVING] {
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
    fs::rename(&record, record.with_file_name(REMOVING)).unwrap();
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
/// directory and the device stand as they stood. In the first row a release that reads the bound record restores
/// the device and then fails at the record's removal, since the kernel moves and unlinks no mount point. In the
/// second it restores and removes its own record, which no mount covers.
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

/// A refusal of trust names the entry whose bytes were judged, by the name at which it stood. Another owner's
/// record that its group can write stands at `mappings` in the first row and at the removal's own name in the
/// second. The release's look at that directory and a read of it with no lock each refuse with `Unruled`, whose
/// path ends in the name that held the record.
///
/// A refusal that names `mappings` whatever was pinned sends its reader to a name that links nothing.
#[test]
fn a_trust_refusal_names_the_entry_that_was_judged() {
    use std::os::unix::fs::PermissionsExt;
    for name in ["mappings", REMOVING] {
        let (fixture, binder, _, text) = interface();
        let beside = fixture.root.join("beside");
        owner_dir(&beside).unwrap();
        let entry = beside.join(name);
        record_at(&entry, &text).unwrap();
        fs::set_permissions(&entry, fs::Permissions::from_mode(0o620)).unwrap();
        let judged = |error: &io::Error| {
            Unruled::of(error).map(|unruled| (unruled.path.clone(), unruled.mode))
        };
        let released = binder.release(std::slice::from_ref(&beside));
        let looked = match &released {
            Err(BindError::Mappings(MappingsError::Io(error))) => judged(error),
            _ => None,
        };
        assert_eq!(
            looked,
            Some((entry.clone(), 0o620)),
            "{name}: the release's look: {released:?}"
        );
        let read = Mappings::ruled_at(&beside).map(|read| read.first_bdf().to_owned());
        let unlocked = match &read {
            Err(MappingsError::Io(error)) => judged(error),
            _ => None,
        };
        assert_eq!(
            unlocked,
            Some((entry, 0o620)),
            "{name}: a read with no lock: {read:?}"
        );
    }
}

/// A lock that moves a record back from the removal's own name and syncs its directory settles what the thread's
/// kept device locks waited for. The first release's removal unlinks the record and fails at the directory's
/// sync, so its thread keeps the device's lock. A record then stands at the removal's own name, as a removal
/// that ended there leaves it. The same thread's next release moves it back, syncs, and restores and removes it.
///
/// A release that leaves the kept locks behind that move meets its own thread's lock at the record's device.
#[test]
fn a_record_moved_back_and_synced_frees_the_device_locks_that_its_thread_kept() {
    let (fixture, binder, record, text) = interface();
    let aside = record.with_file_name(REMOVING);
    let fault = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let (unsynced, _) = scripted_run(&fault, |_| {}, || binder.release(&[]));
    assert!(
        matches!(
            &unsynced,
            Err(BindError::Step { step: "mappings", error: Some(error), .. })
                if error.raw_os_error() == Some(libc::EIO)
        ),
        "premise: a removal whose sync fails: {unsynced:?}"
    );
    assert_eq!(text_at(&record), None, "premise: the unlink ran");
    let kept = DeviceLock::acquire(&fixture.device_locks(), ENI_BDF).map(drop);
    assert!(kept.is_err(), "premise: the thread keeps the device's lock");
    record_at(&aside, &text).unwrap();
    let released = binder.release_found(&[]).0;
    assert!(
        matches!(released, Ok(Some(Released::Restored))),
        "a release behind a record that its lock moved back: {released:?}"
    );
    assert_eq!([text_at(&record), text_at(&aside)], [None, None]);
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

/// A release whose state path is the empty spelling takes the working directory, as the owner lock does for that
/// spelling. The thread's working directory is a state directory that holds the record of a bind, and a release
/// that names no record restores the device and removes the record. The working directory is then a directory
/// that holds neither a lock file nor a record: the release goes the locked road there as well, so the lock's own
/// checks judge the directory, and it answers that the directory holds nothing to release behind a lock file
/// that its lock made.
///
/// A release that opens the spelling as it is given refuses at its lock. One that answers for a vacant working
/// directory from its short look makes no lock file, and no check of the lock has judged the directory.
#[test]
fn a_release_of_an_empty_state_path_takes_the_working_directory() {
    in_own_working_directory(|| {
        let (fixture, _binder, record, _) = interface();
        std::env::set_current_dir(fixture.state_dir()).unwrap();
        let mut here = new_binder(&fixture);
        here.state_dir = PathBuf::new();
        let released = here.release_found(&[]).0;
        std::env::set_current_dir(&fixture.root).unwrap();
        assert!(
            matches!(released, Ok(Some(Released::Restored))),
            "a release whose state path is the empty spelling: {released:?}"
        );
        assert_eq!(text_at(&record), None, "the release removed the record");
        assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
        let vacant = fixture.root.join("vacant");
        owner_dir(&vacant).unwrap();
        std::env::set_current_dir(&vacant).unwrap();
        let unrecorded = here.release_found(&[]).0;
        std::env::set_current_dir(&fixture.root).unwrap();
        let names = entries(&vacant).into_iter().map(|(name, ..)| name);
        assert_eq!(
            (format!("{unrecorded:?}"), names.collect::<Vec<_>>()),
            ("Ok(None)".to_owned(), vec![LOCK_NAME.to_owned()]),
            "a release of a vacant working directory under the empty spelling, and the directory's entries"
        );
    });
}

/// An entry at the removal's own name is judged by one rule by every reader: a read that moves nothing takes
/// from that name no entry on another mount than its directory's, which the owner lock would not take back as
/// the directory's record. The two mount IDs of the entry's pin are scripted apart, and the read refuses by them.
///
/// A read that pins the entry with no comparison of its mount returns a record that the lock refuses.
#[test]
fn a_record_set_aside_on_another_mount_than_its_directory_is_refused_by_a_read_that_moves_nothing()
{
    let (fixture, _binder, _, text) = interface();
    let beside = fixture.root.join("beside");
    owner_dir(&beside).unwrap();
    record_at(beside.join(REMOVING), &text).unwrap();
    MOUNTED.set(Some((7, 3)));
    let read = Mappings::ruled_at(&beside).map(|read| read.first_bdf().to_owned());
    MOUNTED.set(None);
    let told = match &read {
        Err(MappingsError::Io(error)) => format!("{:?}: {error}", error.kind()),
        other => format!("{other:?}"),
    };
    assert_eq!(
        told,
        "InvalidData: the file mappings.removing stands on another mount (mount ID 7) than its directory \
         (mount ID 3)",
        "a read with no lock of a record set aside on another mount"
    );
}

/// A look at the record's name that fails beside an entry at the removal's own name shows neither a record there
/// nor none, so the owner lock refuses on it. A record stands at the removal's own name alone, as a removal that
/// ended between its move and its unlink leaves it, and the lock's look at `mappings` fails with `EIO`. The
/// release refuses at its lock with a text that names the removal's name and the look's error; the entry keeps
/// its inode and its bytes, no entry comes to stand at `mappings`, and no driver file is written.
///
/// A lock that goes on behind a look that did not read leaves the record where it stands, and the release
/// answers that the directory holds nothing to release.
#[test]
fn a_look_at_the_record_s_name_that_fails_beside_a_record_set_aside_refuses_the_lock() {
    let (fixture, binder, record, _) = interface();
    fs::rename(&record, record.with_file_name(REMOVING)).unwrap();
    let before = (kernel_logs(&binder), entries(&fixture.state_dir()));
    let fault = [(RecordStep::Probe, Scripted::Errno(libc::EIO))];
    let (released, _) = scripted_run(&fault, |_| {}, || binder.release_found(&[]).0);
    let told = match &released {
        Err(BindError::Lock(error)) => error.to_string(),
        other => panic!("a release whose lock's look at the record's name failed: {other:?}"),
    };
    assert!(
        told.contains("\"mappings.removing\"") && told.contains("code: 5"),
        "the lock's refusal names the removal's name and the look's error: {told}"
    );
    assert_eq!(
        (kernel_logs(&binder), entries(&fixture.state_dir())),
        before,
        "the driver writes and the directory"
    );
}

/// The device locks that a thread keeps behind a removal whose directory sync failed wait for a sync of that
/// directory, by its device and inode. The thread's binder names its state directory by a relative spelling.
/// Behind the failed sync the thread's working directory changes, so the same spelling names another directory,
/// which holds a lock file and no record. A release there syncs that directory and answers that it holds
/// nothing to release, and the device's lock stays kept.
///
/// A thread that keeps its locks by the spelling of the state path frees them behind the sync of the other
/// directory.
#[test]
fn a_sync_of_another_directory_under_the_same_spelling_frees_no_kept_device_lock() {
    in_own_working_directory(|| {
        let (fixture, _binder, _record, _) = interface();
        let state = fixture.state_dir();
        let (above, name) = (state.parent().unwrap(), state.file_name().unwrap());
        std::env::set_current_dir(above).unwrap();
        let mut here = new_binder(&fixture);
        here.state_dir = PathBuf::from(name);
        let fault = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
        let (unsynced, _) = scripted_run(&fault, |_| {}, || here.release(&[]));
        let kept = || {
            let taken = DeviceLock::acquire(&fixture.device_locks(), ENI_BDF);
            taken.map(drop).map_err(|error| error.kind())
        };
        let premise = matches!(
            &unsynced,
            Err(BindError::Step {
                step: "mappings",
                ..
            })
        );
        assert!(
            premise && kept() == Err(io::ErrorKind::WouldBlock),
            "premise: a removal whose sync fails keeps the device's lock: {unsynced:?}"
        );
        let elsewhere = fixture.root.join("elsewhere");
        let other = elsewhere.join(name);
        owner_dir(&other).unwrap();
        drop(OwnerLock::acquire(&other).expect("premise: the other directory takes a lock file"));
        std::env::set_current_dir(&elsewhere).unwrap();
        let released = here.release_found(&[]).0;
        std::env::set_current_dir(above).unwrap();
        assert!(
            matches!(released, Ok(None)),
            "a release of the other directory under the same spelling: {released:?}"
        );
        assert_eq!(
            kept(),
            Err(io::ErrorKind::WouldBlock),
            "the lock kept for the first directory, behind a sync of the other one"
        );
    });
}

/// A record that a lock moved back from the removal's own name, with the directory's sync behind the move
/// failed, stands at its name, and the thread still keeps its device locks: the sync that they wait for has not
/// answered. The thread's next lock of that directory syncs it, which frees them, and its release restores the
/// device and removes the record.
///
/// A thread that frees its locks only where its own lock moved a record back meets its own lock at the record's
/// device, since this lock finds the record at its name and moves nothing.
#[test]
fn a_record_moved_back_whose_sync_failed_is_settled_by_the_thread_s_next_lock() {
    let (fixture, binder, record, text) = interface();
    let aside = record.with_file_name(REMOVING);
    let fault = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let (unsynced, _) = scripted_run(&fault, |_| {}, || binder.release(&[]));
    let kept = || {
        let taken = DeviceLock::acquire(&fixture.device_locks(), ENI_BDF);
        taken.map(drop).map_err(|error| error.kind())
    };
    let premise = matches!(
        &unsynced,
        Err(BindError::Step {
            step: "mappings",
            ..
        })
    );
    assert!(
        premise && kept() == Err(io::ErrorKind::WouldBlock),
        "premise: a removal whose sync fails keeps the device's lock: {unsynced:?}"
    );
    record_at(&aside, &text).unwrap();
    let (unmoved, _) = scripted_run(&fault, |_| {}, || binder.release_found(&[]).0);
    assert!(
        matches!(&unmoved, Err(BindError::Lock(_))),
        "premise: a lock whose move back no sync followed refuses: {unmoved:?}"
    );
    assert_eq!(
        ([text_at(&record), text_at(&aside)], kept()),
        ([Some(text), None], Err(io::ErrorKind::WouldBlock)),
        "premise: the record went back to its name, and the thread keeps the device's lock"
    );
    let released = binder.release_found(&[]).0;
    assert!(
        matches!(released, Ok(Some(Released::Restored))),
        "a release behind a move back whose sync failed: {released:?}"
    );
    assert_eq!([text_at(&record), text_at(&aside)], [None, None]);
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

/// Behind an unlink that ran, the removal syncs its directory whatever the count of links shows. Another file
/// takes the removal's own name between the removal's last look and its unlink, so the count does not show the
/// file that was read to have lost its name. In the first row the sync answers, and the release's refusal holds
/// the count's words alone. In the second the sync fails, the refusal holds the words of both failures, and the
/// thread keeps the device's lock.
///
/// A removal that ends on the count ahead of its sync leaves an unlink that no sync followed and tells nothing
/// of it.
#[test]
fn a_removal_whose_unlink_ran_syncs_its_directory_whatever_the_count_shows() {
    for synced in [true, false] {
        let (fixture, binder, record, text) = interface();
        let aside = record.with_file_name(REMOVING);
        let [other, kept] = ["other-file", "read-record"].map(|name| fixture.root.join(name));
        record_at(&other, &text).unwrap();
        let ahead = ahead_of("recordUnlink", move || {
            fs::rename(&aside, &kept).unwrap();
            fs::rename(&other, &aside).unwrap();
        });
        let fault = match synced {
            true => Vec::new(),
            false => vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))],
        };
        let (released, reached) = scripted_run(&fault, |_| {}, || binder.release(&[]));
        drop(ahead);
        let told = match &released {
            Err(BindError::Step {
                step: "mappings",
                error: Some(error),
                ..
            }) => error.to_string(),
            other => {
                panic!("synced {synced}: a release whose removal unlinked another file: {other:?}")
            }
        };
        let steps: Vec<RecordStep> = reached.into_iter().map(|(step, _)| step).collect();
        assert!(
            steps.ends_with(&[
                RecordStep::Unlink,
                RecordStep::DirectoryOpen,
                RecordStep::DirectorySync
            ]),
            "synced {synced}: the removal's steps end with the unlink and the directory's sync: {steps:?}"
        );
        let words = [
            "does not show",
            "the sync of the directory behind that unlink failed as well",
        ];
        assert_eq!(
            words.map(|word| told.contains(word)),
            [true, !synced],
            "synced {synced}: the words of the count and of the sync: {told}"
        );
        let lock = DeviceLock::acquire(&fixture.device_locks(), ENI_BDF).map(drop);
        assert!(
            synced || lock.is_err(),
            "the thread keeps the device's lock behind a sync that failed"
        );
    }
}

/// A record that a lock takes back from the removal's own name is released as every record is: by the record,
/// whatever its devices show. A removal that ended between its move and its unlink had ended its work on the
/// devices, and a build that knows no removal's name can bind and release in the directory behind it with the
/// entry left where it stands. The case lays that state: the record's device stands on its own driver, as the
/// record's release left it, and the record stands at the removal's own name alone. The next release restores
/// the recorded device once more, with the empty override written and the recorded MTU, link, address and route
/// set, answers `Restored` and removes the entry, and a bind goes on behind it.
///
/// A release that refuses there, one that leaves the entry and one that restores a part of the record are each
/// rejected by the list of the driver files that it wrote and of the commands that it ran.
#[test]
fn a_record_taken_back_behind_restored_devices_restores_them_once_more_and_is_removed() {
    let (fixture, binder, record, text) = interface();
    let aside = record.with_file_name(REMOVING);
    let ended = binder.release(&[]);
    assert!(
        matches!(ended, Ok(())) && text_at(&record).is_none(),
        "premise: the release that the record's removal belongs to: {ended:?}"
    );
    record_at(&aside, &text).unwrap();
    let before = kernel_logs(&binder);
    let released = binder.release_found(&[]).0;
    let wrote = format!("{:?}", &binder.kernel.writes.borrow()[before[0]..]);
    let ran = format!("{:?}", &binder.kernel.runs.borrow()[before[1]..]);
    let emptied = format!("[(\"bus/pci/devices/{ENI_BDF}/driver_override\", \"\\n\")]");
    let set = [
        "ip -V",
        "ip -json link show",
        "ip link set dev if6 mtu 9001",
        "ip link set dev if6 up",
        "ip addr replace 10.0.1.5/24 brd 10.0.1.255 metric 1003 dev if6",
        "ip -4 -o route show table all dev if6",
        "ip -4 -o route show table all",
        "ip -json link show",
        "ip route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 dev if6",
    ];
    assert_eq!(
        (format!("{released:?}"), wrote, ran),
        ("Ok(Some(Restored))".to_owned(), emptied, format!("{set:?}")),
        "the release of the record taken back, the driver files that it wrote and the commands that it ran"
    );
    assert_eq!([text_at(&record), text_at(&aside)], [None, None]);
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
    let bound = bind_eni(&binder, None, &FakeMetadata::new()).map(drop);
    assert!(bound.is_ok(), "a bind behind that release: {bound:?}");
}
