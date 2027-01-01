//! A release acts on the record and in the directory that it judged.
//!
//! A release judges the mappings record by one read under the owner lock, and the tool judges the state directory
//! ahead of that lock. Between a judgment and the act on it, each case puts another entry at the name, or finds
//! what a removal cut short left at the name that it moves the record to. The other entry keeps its bytes and its
//! place.

use std::cell::Cell;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use super::OtherDirectory;
use super::binder::{BindError, Binder, admit_state_dir, mappings_path};
use super::binder_tests::{bind_eni, held_state, kernel_logs, new_binder, observed};
use super::configfs_pin_tests::{NO_MOUNT, in_a_copy, mount_code, own_user_namespace};
use super::fixture::{
    BDF, BOOT, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, euid, not_run, owner_dir,
    record_at, run_body,
};
use super::held_directory::{MOUNTED, Misplaced, PINNED};
use super::kind::DeviceRequest;
use super::mappings::{MappingsError, RemovalRefusal, Unconfirmed};
use super::marked_directory_tests::{ACTS, MARK, laid_out, plant, run, standing};
use super::record_step::{RecordStep, SCRIPT, Scripted, scripted_run};
use super::release_identity_tests::{BOTH, on_nvme_as_another, recorded};
use super::replay_control::ahead_of;

/// Binds the fixture's ENI alone. Returns the binder, the record's path and bytes, and the bytes of a record that
/// names another ENI.
fn bound(fixture: &Fixture) -> (Binder<FakeKernel>, PathBuf, String, String) {
    let binder = new_binder(fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
    let record = mappings_path(&binder.state_dir);
    let own = fs::read_to_string(&record).unwrap();
    let other = own.replace("eni-0123456789abcdef0", "eni-0fedcba9876543210");
    assert_ne!(own, other, "premise: another record");
    (binder, record, own, other)
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

/// The entries at a removal's name beside `record`, each as the number in its name, its own inode number and its text.
pub(super) fn set_aside(record: &Path) -> Vec<(u64, u64, String)> {
    let Ok(entries) = fs::read_dir(record.parent().unwrap()) else {
        return Vec::new();
    };
    let stated = |path: PathBuf| {
        let name = path.file_name()?.to_str()?;
        let number = name.strip_prefix("mappings.removing.")?.parse().unwrap();
        let own = fs::symlink_metadata(&path).unwrap().ino();
        Some((number, own, read(&path).unwrap()))
    };
    entries
        .filter_map(|entry| stated(entry.unwrap().path()))
        .collect()
}

/// Moves `entry` to a removal's name beside it: the one of its own inode number, or that of the next number.
fn put_aside(entry: &Path, another: bool) -> PathBuf {
    let number = fs::metadata(entry).unwrap().ino() + u64::from(another);
    let aside = entry.with_file_name(format!("mappings.removing.{number}"));
    fs::rename(entry, &aside).unwrap();
    aside
}

/// Cuts a release of `binder` ahead of the unlink of its record, as a kill there does.
fn cut_ahead_of_its_unlink(binder: &Binder<FakeKernel>) {
    let at_the_unlink = |step| assert!(step != RecordStep::Unlink, "the release is cut");
    let release = || scripted_run(&[], at_the_unlink, || binder.release(&[]));
    let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(release));
    assert!(cut.is_err(), "premise: the release reaches its unlink");
    SCRIPT.with(|script| script.borrow_mut().take());
}

/// The cause that a release's failed removal of its record carries.
fn removal(released: Result<(), BindError>) -> std::io::Error {
    match released {
        Err(BindError::Step {
            step: "mappings",
            error: Some(error),
            ..
        }) => error,
        other => panic!("the release does not end at its removal: {other:?}"),
    }
}

/// Another record takes the record's name behind the locked read. The release restored the devices of the record
/// that it read, and the record at the name is not that one: it stays, and the release reports no success. A
/// release that removes the entry at the name unread deletes it and succeeds.
#[test]
fn a_record_put_in_place_behind_the_locked_read_stays_and_the_release_refuses() {
    let fixture = Fixture::new(4096);
    let (binder, record, _, other) = bound(&fixture);
    let beside = fixture.root.join("beside");
    record_at(&beside, &other).unwrap();
    let at = record.clone();
    let swap = ahead_of("readRecord", move || {
        PINNED.set(Some(Box::new(move || fs::rename(&beside, &at).unwrap())));
    });
    let released = binder.release(&[]);
    drop(swap);
    let error = removal(released);
    assert_eq!(Unconfirmed::of(&error), Some(Unconfirmed::Displaced));
    assert_eq!(read(&record), Some(other), "the record at the name");
    assert_eq!(set_aside(&record), []);
}

/// Another record takes the record's name right ahead of the removal's first call. That call moves the other
/// record, and the look behind the move finds it: it goes back to the record's name. A removal that looks at the
/// name and then unlinks it deletes the other record here.
#[test]
fn a_record_put_in_place_behind_the_removal_s_look_goes_back_to_its_name() {
    let fixture = Fixture::new(4096);
    let (binder, record, _, other) = bound(&fixture);
    let beside = fixture.root.join("beside");
    record_at(&beside, &other).unwrap();
    let at = record.clone();
    let swap = move |step| {
        if matches!(step, RecordStep::Rename | RecordStep::Unlink) && beside.exists() {
            fs::rename(&beside, &at).unwrap();
        }
    };
    let (released, _) = scripted_run(&[], swap, || binder.release(&[]));
    let error = removal(released);
    assert_eq!(Unconfirmed::of(&error), Some(Unconfirmed::Displaced));
    assert_eq!(read(&record), Some(other), "the record at the name");
    assert_eq!(set_aside(&record), []);
}

/// Another record stands at the name behind the locked read, so the removal's move takes it, and a third one takes the
/// name ahead of the way back. The way back replaces no entry, so both stay, the third at the name and the moved one at
/// the removal's name, which states the number of the file that the release read. The line says why the removal failed,
/// where the moved one stands and why it did not go back, and the next release refuses over it. A way back that replaces
/// deletes the third, and a name with the number of the file that stands at the record's name lets the next lock delete
/// the moved one.
#[test]
fn a_third_record_put_in_place_ahead_of_the_way_back_stays_beside_the_moved_one_and_the_line_names_it()
 {
    let fixture = Fixture::new(4096);
    let (binder, record, _, other) = bound(&fixture);
    let (beside, third) = (fixture.root.join("beside"), fixture.root.join("third"));
    let judged = fs::metadata(&record).unwrap().ino();
    record_at(&beside, &other).unwrap();
    record_at(&third, "third").unwrap();
    let (at, name) = (record.clone(), record.clone());
    let swap = ahead_of("readRecord", move || {
        PINNED.set(Some(Box::new(move || fs::rename(&beside, &at).unwrap())));
    });
    let at_the_look = move |step| {
        if step == RecordStep::Probe && third.exists() {
            fs::rename(&third, &name).unwrap();
        }
    };
    let (released, _) = scripted_run(&[], at_the_look, || binder.release(&[]));
    drop(swap);
    let error = removal(released);
    assert_eq!(error.kind(), io::ErrorKind::NotFound, "the removal's own");
    let line = error.to_string();
    let back = "its move back failed (File exists (os error 17))";
    for cause in [
        "the record's name links another file than the one read, or none",
        &format!("stands at \"mappings.removing.{judged}\": {back}"),
    ] {
        assert!(line.contains(cause), "{line}");
    }
    let stands = || {
        let [(number, own, text)] = &set_aside(&record)[..] else {
            panic!("one entry at a removal's name");
        };
        assert!(*number == judged && *own != judged, "{number} and {own}");
        assert_eq!(text, &other);
        assert_eq!(read(&record).as_deref(), Some("third"));
    };
    stands();
    let again = binder.release(&[]);
    assert!(
        matches!(&again, Err(BindError::Lock(error)) if RemovalRefusal::of(error).is_some()),
        "{again:?}"
    );
    stands();
}

/// A release is cut behind its move and ahead of its unlink. The next command of the directory ends the removal, whichever
/// it is: a release then finds no record, a bind writes its own, and a record that stands at the name by then is not
/// touched. A lock that leaves the entry leaves it for good, and one that puts it back gives the directory a record whose
/// devices are free.
#[test]
fn the_next_command_ends_a_removal_that_was_cut_ahead_of_its_unlink() {
    for next in ["release", "bind", "bind over a record"] {
        let fixture = Fixture::new(4096);
        let (binder, record, own, other) = bound(&fixture);
        cut_ahead_of_its_unlink(&binder);
        assert_eq!(observed(&fixture, ENI_BDF), (Some("ena".into()), None));
        let [(number, inode, text)] = &set_aside(&record)[..] else {
            panic!("{next}: one entry at a removal's name");
        };
        assert_eq!((number, text), (inode, &own), "{next}");
        assert_eq!(read(&record), None, "{next}");
        match next {
            "release" => {
                let found = binder.release_found(&held_state(&binder), &[]).0;
                assert!(matches!(found, Ok(None)), "{found:?}");
                assert_eq!(read(&record), None);
            }
            "bind" => {
                bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
                assert_eq!(read(&record), Some(own));
            }
            _ => {
                record_at(&record, &other).unwrap();
                let refused = bind_eni(&binder, None, &FakeMetadata::new());
                let bound = matches!(refused, Err(BindError::AlreadyBound { .. }));
                assert!(bound, "{refused:?}");
                assert_eq!(read(&record), Some(other));
            }
        }
        assert_eq!(set_aside(&record), [], "{next}");
    }
}

/// A removal's own entry stands beside what each command finds, with a mark of the running boot or with none. The lock
/// ends the removal, and the command then ends as over the same directory without the entry: it goes on, or it refuses for
/// the mark and changes nothing else.
#[test]
fn a_removal_s_own_entry_changes_no_command_s_end() {
    for act in ACTS {
        for marked in [false, true] {
            let (fixture, binder, boot) = laid_out(act);
            let record = mappings_path(&binder.state_dir);
            if marked {
                plant(&binder, MARK, boot);
            }
            let before = standing(&fixture, &binder);
            let spent = record.with_file_name("spent");
            record_at(&spent, "a record that a release had ended\n").unwrap();
            put_aside(&spent, false);
            let ended = run(act, &binder);
            assert_eq!(set_aside(&record), [], "{act:?}, marked: {marked}");
            match marked {
                false => ended.unwrap_or_else(|refused| panic!("{act:?}: {refused:?}")),
                true => {
                    assert!(
                        matches!(ended, Err(BindError::Marked(_))),
                        "{act:?}: {ended:?}"
                    );
                    assert_eq!(standing(&fixture, &binder), before, "{act:?}");
                }
            }
        }
    }
}

/// An entry at a removal's name is another file than the name states, alone or beside a record, with a mark of the running
/// boot or with none. Every bind and every release refuses by one error that names the entry, ahead of the sweep of a
/// staging file, of the mark, of the record and of each driver, and every entry stays. A lock that ends each entry at such
/// a name deletes a record that nobody judged.
#[test]
fn every_command_refuses_over_an_entry_of_another_number_and_changes_nothing() {
    for act in ACTS {
        for (beside, marked) in [(false, false), (true, false), (false, true), (true, true)] {
            let row = format!("{act:?}, beside a record: {beside}, marked: {marked}");
            let (fixture, binder, boot) = laid_out(act);
            let record = mappings_path(&binder.state_dir);
            let moved = match record.exists() && !beside {
                true => record.clone(),
                false => record.with_file_name("moved"),
            };
            if !moved.exists() {
                record_at(&moved, "no record\n").unwrap();
            }
            let aside = put_aside(&moved, true);
            record_at(record.with_file_name("mappings.tmp"), "").unwrap();
            if marked {
                plant(&binder, MARK, boot);
            }
            let before = standing(&fixture, &binder);
            let Err(BindError::Lock(error)) = run(act, &binder) else {
                panic!("{row}: no refusal of the lock");
            };
            let name = aside.file_name().unwrap().to_owned();
            let refused = RemovalRefusal { name };
            assert_eq!(RemovalRefusal::of(&error), Some(&refused), "{row}");
            let text = error.to_string();
            assert!(text.contains(refused.name.to_str().unwrap()), "{text}");
            assert_eq!(standing(&fixture, &binder), before, "{row}");
        }
    }
}

/// A directory holds an entry at a removal's name and no lock file and no record. Where the entry is the removal's own, a
/// release ends it. A copy of the directory gives the entry another inode, and the release refuses. One that looks for the
/// lock file and the record alone answers over both that there is nothing to release, and leaves the entry.
#[test]
fn a_removal_s_entry_is_judged_where_no_lock_file_and_no_record_stands_and_a_copy_s_refuses() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    fs::create_dir_all(&binder.state_dir).unwrap();
    let record = mappings_path(&binder.state_dir);
    let spent = || {
        record_at(&record, "spent\n").unwrap();
        put_aside(&record, false)
    };
    spent();
    let found = binder.release_found(&held_state(&binder), &[]).0;
    assert!(matches!(found, Ok(None)), "{found:?}");
    assert_eq!(set_aside(&record), []);
    fs::remove_file(record.with_file_name("bind.lock")).unwrap();
    let (aside, copy) = (spent(), record.with_file_name("copy"));
    fs::copy(&aside, &copy).unwrap();
    fs::rename(&copy, &aside).unwrap();
    let refused = binder.release_found(&held_state(&binder), &[]).0;
    assert!(
        matches!(&refused, Err(BindError::Lock(error)) if RemovalRefusal::of(error).is_some()),
        "{refused:?}"
    );
    assert_eq!(set_aside(&record).len(), 1);
}

/// The admitted directory holds nothing, and it leaves its path ahead of the release. The release takes no lock over an
/// empty directory, and refuses as one that takes it does, by the absent path and by another directory at it. A release
/// that reads the held directory alone answers that the directory at the path holds no record.
#[test]
fn a_release_over_an_empty_directory_refuses_where_its_path_names_none_or_another_by_then() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let (state, aside) = (binder.state_dir.clone(), fixture.root.join("aside"));
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&state)
        .unwrap();
    let admitted = admit_state_dir(&state, euid()).unwrap();
    let released = || binder.release_found(&admitted, &[]).0;
    assert!(matches!(released(), Ok(None)), "control: the path stands");
    fs::rename(&state, &aside).unwrap();
    let absent = released();
    assert!(
        matches!(&absent, Err(BindError::Lock(error)) if error.kind() == io::ErrorKind::NotFound),
        "{absent:?}"
    );
    fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
    let another = released();
    assert!(
        matches!(&another, Err(BindError::Lock(error)) if OtherDirectory::of(error).is_some()),
        "{another:?}"
    );
    for directory in [&state, &aside] {
        assert_eq!(fs::read_dir(directory).unwrap().count(), 0, "{directory:?}");
    }
}

/// The unlink fails and so does the way back, so the record stands at the removal's name and no unlink waits for a
/// sync. The release gives the device's lock back, where one that looks at the record's own name alone keeps it in the
/// process. The next release ends the removal.
#[test]
fn a_release_whose_record_stays_at_the_removal_s_name_keeps_no_device_lock() {
    if euid() == 0 {
        eprintln!("not run: root renames in a directory whose mode refuses it");
        return;
    }
    let fixture = Fixture::new(4096);
    let (binder, record, own, _) = bound(&fixture);
    let state = binder.state_dir.clone();
    let mode = |mode| fs::set_permissions(&state, fs::Permissions::from_mode(mode)).unwrap();
    let shut = state.clone();
    let at_the_unlink = move |step| {
        if step == RecordStep::Unlink {
            fs::set_permissions(&shut, fs::Permissions::from_mode(0o500)).unwrap();
        }
    };
    let refused = Scripted::Errno(libc::EIO);
    let fails = [(RecordStep::Unlink, refused)];
    let (released, _) = scripted_run(&fails, at_the_unlink, || binder.release(&[]));
    mode(0o700);
    let line = removal(released).to_string();
    for cause in [
        "Input/output error",
        "its move back failed (Permission denied",
    ] {
        assert!(line.contains(cause), "{line}");
    }
    assert_eq!(read(&record), None);
    let left = set_aside(&record);
    assert!(
        matches!(&left[..], [(number, inode, text)] if number == inode && *text == own),
        "{left:?}"
    );
    super::fixture::device_acquired_once_free(&fixture.device_locks(), ENI_BDF).unwrap();
    let found = binder.release_found(&held_state(&binder), &[]).0;
    assert!(matches!(found, Ok(None)), "{found:?}");
    assert_eq!(set_aside(&record), []);
}

/// Another directory takes the state directory's path behind its admission. The release refuses, and the other
/// directory keeps its one entry, a staging file that the owner lock's sweep would remove, and gets no lock file.
/// A release that opens the path again locks and sweeps the other directory.
#[test]
fn a_directory_put_at_the_path_behind_the_admission_is_neither_locked_nor_swept() {
    let fixture = Fixture::new(4096);
    let (binder, record, own, _) = bound(&fixture);
    let state = binder.state_dir.clone();
    let (aside, other) = (fixture.root.join("aside"), fixture.root.join("other"));
    fs::DirBuilder::new().mode(0o700).create(&other).unwrap();
    record_at(other.join("mappings.tmp"), "").unwrap();
    let admitted = admit_state_dir(&state, euid()).unwrap();
    fs::rename(&state, &aside).unwrap();
    fs::rename(&other, &state).unwrap();
    let released = [
        binder.release_found(&admitted, &[]).0.map(drop),
        (binder.release_expecting(&admitted, &[], VOLUME, false).0).map(drop),
    ];
    let entries = fs::read_dir(&state).unwrap();
    let mut entries: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
    entries.sort();
    for released in released {
        assert!(matches!(released, Err(BindError::Lock(_))), "{released:?}");
    }
    assert_eq!(entries, ["mappings.tmp"], "the other directory's entries");
    assert_eq!(read(&aside.join(record.file_name().unwrap())), Some(own));
}

/// A `mappings` that stands on a mount of its own is refused ahead of every driver write: the release's own
/// record, whose removal would fail behind the restore, and another owner's. The mount IDs are scripted at the
/// one comparison of the read, so the case asks no right to mount.
#[test]
fn a_record_on_a_mount_of_its_own_is_refused_ahead_of_every_driver_write() {
    for (read_at, theirs) in [("readRecord", false), ("consultRead", true)] {
        let fixture = Fixture::new(4096);
        let (binder, record, own, _) = bound(&fixture);
        let peer = fixture.root.join("owner-b");
        owner_dir(&peer).unwrap();
        record_at(mappings_path(&peer), &own).unwrap();
        let others = Vec::from_iter(theirs.then_some(peer));
        let before = (kernel_logs(&binder), observed(&fixture, ENI_BDF));
        let mounted = ahead_of(read_at, || MOUNTED.set(Some((41, 40))));
        let refused = binder.release(&others);
        drop(mounted);
        assert_eq!(MOUNTED.take(), None, "premise: {read_at} compares");
        let Err(BindError::Mappings(MappingsError::Io(error))) = refused else {
            panic!("{read_at}: {refused:?}");
        };
        let place = Misplaced::of(&error);
        let other_mount = matches!(place, Some(Misplaced::OtherMount { .. }));
        assert!(other_mount, "{read_at}: {error:?}");
        let after = (kernel_logs(&binder), observed(&fixture, ENI_BDF));
        assert_eq!((after, read(&record)), (before, Some(own)), "{read_at}");
    }
}

/// A file is bound over the name `mappings` by a real mount, in a user and a mount namespace of a copy's own: over the
/// release's own record, and over the record of a peer that claims no device of the release. The bound file holds the
/// record's own bytes on the same file system, so the mount alone tells it from the record. The release refuses ahead of
/// every driver write. Outside the namespace, where nothing covers the name, the same release goes through. A read that
/// crosses the mount restores the devices: behind its own record it then fails at the removal, and behind the peer's it
/// ends as if nothing stood over the name. A host that refuses the user namespace fails the case, and one that refuses
/// the mount does not run it.
#[test]
fn a_file_bound_over_a_record_s_name_refuses_the_release_ahead_of_every_driver_write() {
    run_body(
        "bind::release_judged_tests::a_file_bound_over_a_record_s_name_refuses_the_release_ahead_of_every_driver_write",
        Duration::from_secs(60),
        || {
            for theirs in [false, true] {
                refused_over_a_bound_file(theirs);
            }
        },
    );
}

fn refused_over_a_bound_file(theirs: bool) {
    let fixture = Fixture::new(4096);
    let (binder, record, own, other) = bound(&fixture);
    let peer = fixture.root.join("owner-b");
    owner_dir(&peer).unwrap();
    let beside = other.replace(ENI_BDF, "0000:00:09.0");
    record_at(mappings_path(&peer), &beside).unwrap();
    let others = [peer];
    let (covered, bytes) = match theirs {
        true => (mappings_path(&others[0]), &beside),
        false => (record.clone(), &own),
    };
    let cover = fixture.root.join("cover");
    record_at(&cover, bytes).unwrap();
    let before = observed(&fixture, ENI_BDF);
    let code = in_a_copy(|| {
        let mounted = own_user_namespace(libc::CLONE_NEWNS)
            .and_then(|()| mount_code(&cover, &covered, c"", libc::MS_BIND));
        if let Err(code) = mounted {
            return code;
        }
        let binder = new_binder(&fixture);
        let refused = binder.release(&others);
        let Err(BindError::Mappings(MappingsError::Io(error))) = &refused else {
            panic!("the release over the bound file: {refused:?}");
        };
        let place = Misplaced::of(error);
        let other_mount = matches!(place, Some(Misplaced::OtherMount { .. }));
        assert!(other_mount, "{error:?}");
        assert_eq!(kernel_logs(&binder), [0; 4], "nothing is written");
        0
    });
    match code {
        0 => {}
        NO_MOUNT => return not_run("this host refuses a mount in a user and mount namespace"),
        code => panic!("a peer's record: {theirs}: the copy exited {code}"),
    }
    assert_eq!(observed(&fixture, ENI_BDF), before);
    assert_eq!(read(&record), Some(own));
    let released = binder.release(&others);
    assert!(released.is_ok(), "control, with no mount: {released:?}");
    assert_eq!(read(&mappings_path(&others[0])), Some(beside));
}

/// The look for the recorded volume's controller reads a serial at a class name, and another controller takes that
/// name ahead of the read of the address. The two are a pair of no device. Another owner's record of an earlier
/// boot names the volume that stands at the recorded address, and the release refuses for it. A look that takes
/// the pair for the recorded device passes over that record and writes the driver of the other owner's volume. So does
/// one that holds its closing read of the serial to the record alone: there the record states another serial than its
/// volume's, the look finds the volume's, and the recorded one stands at the address for the closing read.
#[test]
fn a_serial_and_an_address_of_two_controllers_pass_over_no_other_owner_s_record() {
    for restated in [false, true] {
        a_look_passes_over_no_other_owner(restated);
    }
}

fn a_look_passes_over_no_other_owner(restated: bool) {
    const ELSEWHERE: &str = "0000:00:1d.0";
    const RESTATED: &str = "vol0aaaaaaaaaaaaaaaa";
    let fixture = Fixture::new(4096);
    let (record, bytes, serial) = on_nvme_as_another(&fixture, false);
    let own = String::from_utf8(bytes).unwrap();
    let theirs = own
        .replace("vol-0123456789abcdef0", "vol-0fedcba9876543210")
        .replace("vol0123456789abcdef0", "vol0fedcba9876543210")
        .replace(BOOT, "6f2a9a1c-0000-4000-8000-000000000000");
    let own = match restated {
        true => own.replace(serial.trim(), RESTATED),
        false => own,
    };
    record_at(&record, &own).unwrap();
    let peer = fixture.root.join("owner-b");
    owner_dir(&peer).unwrap();
    record_at(mappings_path(&peer), &theirs).unwrap();
    let listing = fixture.host.sys.join("class/nvme");
    fixture.controller("nvme7", ELSEWHERE, "vol0bbbbbbbbbbbbbbbb", 4096);
    for name in ["nvme0", "nvme7"] {
        fs::remove_dir_all(listing.join(name)).unwrap();
    }
    let entry = listing.join("nvme1");
    let another = fs::read_to_string(entry.join("serial")).unwrap();
    let stands = move |serial: &str, function: &Path| {
        for name in ["serial", "device"] {
            fs::remove_file(entry.join(name)).unwrap();
        }
        fs::write(entry.join("serial"), serial).unwrap();
        symlink(function, entry.join("device")).unwrap();
    };
    stands(&serial, &fixture.host.pci(ELSEWHERE));
    let found = fixture.host.resolve(&DeviceRequest::ebs(VOLUME));
    assert_eq!(
        found.map(|found| found.bdf).as_deref(),
        Ok(ELSEWHERE),
        "premise: the look finds the volume's controller"
    );
    let binder = new_binder(&fixture);
    let function = fixture.host.pci(BDF);
    let shown = match restated {
        true => format!("{RESTATED:<20}\n"),
        false => another,
    };
    let taken = Rc::new(Cell::new(false));
    let ran = taken.clone();
    let swap = ahead_of("serial", move || {
        stands(&shown, &function);
        ran.set(true);
    });
    let refused = binder.release(std::slice::from_ref(&peer));
    drop(swap);
    assert!(
        taken.get(),
        "premise: the name is taken behind the look's open"
    );
    let Err(BindError::OtherOwner { bdf, state_dir, .. }) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!((bdf.as_str(), &state_dir), (BDF, &peer));
    assert_eq!(kernel_logs(&binder), [0; 4], "nothing is written");
    let records = (read(&record), read(&mappings_path(&peer)));
    assert_eq!(records, (Some(own), Some(theirs)));
}

/// The controller refuses its first write, and the ENI's function leaves its address meanwhile. The release tries
/// both restores and keeps the record, and its one line names what stopped each of them. A release that answers
/// the first error alone says nothing of the ENI.
#[test]
fn a_release_whose_two_restores_fail_names_both_and_keeps_the_record() {
    let fixture = Fixture::new(4096);
    let record = recorded(&fixture, BOTH, true);
    let bytes = read(&record);
    let binder = new_binder(&fixture);
    let (function, left) = (fixture.host.pci(ENI_BDF), fixture.root.join("left"));
    let unbind = "vfio-pci/unbind=0000:00:1f.0";
    let leaves = Box::new(move || fs::rename(function, left).unwrap());
    binder.kernel.before_write.replace(Some((unbind, leaves)));
    binder.kernel.fail.replace(Some(unbind));
    let refused = binder.release(&[]).unwrap_err().to_string();
    let second = ", and the restore of the ENI: Changed; device now ";
    assert!(refused.starts_with("unbind failed: "), "{refused}");
    assert!(refused.contains(second), "{refused}");
    assert_eq!(read(&record), bytes);
}
