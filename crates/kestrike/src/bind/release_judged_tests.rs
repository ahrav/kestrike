//! A release acts on the record and in the directory that it judged.
//!
//! A release judges the mappings record by one read under the owner lock, and the tool judges the state directory
//! ahead of that lock. Between a judgment and the act on it, each case puts another entry at the name, or finds
//! what a removal cut short left there. The other entry keeps its bytes and its place.

use std::fs;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};

use super::binder::{BindError, Binder, admit_state_dir, mappings_path};
use super::binder_tests::{bind_eni, kernel_logs, new_binder, observed};
use super::fixture::{
    BDF, BOOT, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, euid, owner_dir, record_at,
};
use super::held_directory::{MOUNTED, Misplaced, PINNED};
use super::mappings::{MappingsError, REMOVING_NAME, Unconfirmed};
use super::record_step::{RecordStep, scripted_run};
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
    assert!(!record.with_file_name(REMOVING_NAME).exists());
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
    assert!(!record.with_file_name(REMOVING_NAME).exists());
}

/// The removal's move takes another record, and a third one takes the record's name ahead of the way back. The way
/// back replaces no entry, so both stay, the third at the name and the moved one at the removal's name, and the
/// line says why the removal failed and where the moved one stands. A way back that replaces deletes the third.
#[test]
fn a_third_record_put_in_place_ahead_of_the_way_back_stays_beside_the_moved_one_and_the_line_names_it()
 {
    let fixture = Fixture::new(4096);
    let (binder, record, _, other) = bound(&fixture);
    let (beside, third) = (fixture.root.join("beside"), fixture.root.join("third"));
    record_at(&beside, &other).unwrap();
    record_at(&third, "third").unwrap();
    let at = record.clone();
    let swap = move |step| match step {
        RecordStep::Rename if beside.exists() => fs::rename(&beside, &at).unwrap(),
        RecordStep::Probe if third.exists() => fs::rename(&third, &at).unwrap(),
        _ => {}
    };
    let (released, _) = scripted_run(&[], swap, || binder.release(&[]));
    let line = removal(released).to_string();
    let moved = record.with_file_name(REMOVING_NAME);
    assert!(
        line.contains("stands at \"mappings.removing\": its move back failed"),
        "{line}"
    );
    let why = "the record's name links another file than the one read, or none";
    assert!(line.contains(why), "{line}");
    assert_eq!(
        (read(&record), read(&moved)),
        (Some("third".into()), Some(other))
    );
}

/// A removal cut behind its move leaves the record at the removal's name alone. The next command over the
/// directory finds the record at its own name again: a bind refuses over it, and a release restores from it and
/// removes it. A lock that leaves the record there lets the bind write a second one.
#[test]
fn a_record_that_a_cut_removal_moved_is_found_at_its_name_by_the_next_bind_and_the_next_release() {
    let fixture = Fixture::new(4096);
    let (binder, record, own, _) = bound(&fixture);
    let removing = record.with_file_name(REMOVING_NAME);
    fs::rename(&record, &removing).unwrap();
    let again = bind_eni(&binder, None, &FakeMetadata::new());
    assert!(
        matches!(again, Err(BindError::AlreadyBound { .. })),
        "{again:?}"
    );
    assert_eq!((read(&record), read(&removing)), (Some(own), None));
    fs::rename(&record, &removing).unwrap();
    binder.release(&[]).unwrap();
    assert_eq!(observed(&fixture, ENI_BDF), (Some("ena".into()), None));
    assert_eq!((read(&record), read(&removing)), (None, None));
}

/// A record stands at the removal's name beside one at the record's own. The lock moves neither, and the release
/// ends at its removal with both kept and the removal's name in its text.
#[test]
fn a_release_keeps_a_record_at_the_removal_s_name_beside_its_own() {
    let fixture = Fixture::new(4096);
    let (binder, record, own, other) = bound(&fixture);
    let removing = record.with_file_name(REMOVING_NAME);
    record_at(&removing, &other).unwrap();
    let error = removal(binder.release(&[]));
    assert!(error.to_string().contains(REMOVING_NAME), "{error}");
    assert_eq!((read(&record), read(&removing)), (Some(own), Some(other)));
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

/// The look for the recorded volume's controller reads a serial at a class name, and another controller takes that
/// name ahead of the read of the address. The two are a pair of no device. Another owner's record of an earlier
/// boot names the volume that stands at the recorded address, and the release refuses for it. A look that takes
/// the pair for the recorded device passes over that record and writes the driver of the other owner's volume.
#[test]
fn a_serial_and_an_address_of_two_controllers_pass_over_no_other_owner_s_record() {
    const ELSEWHERE: &str = "0000:00:1d.0";
    let fixture = Fixture::new(4096);
    let (record, bytes, serial) = on_nvme_as_another(&fixture, false);
    let own = String::from_utf8(bytes).unwrap();
    let theirs = own
        .replace("vol-0123456789abcdef0", "vol-0fedcba9876543210")
        .replace("vol0123456789abcdef0", "vol0fedcba9876543210")
        .replace(BOOT, "6f2a9a1c-0000-4000-8000-000000000000");
    let peer = fixture.root.join("owner-b");
    owner_dir(&peer).unwrap();
    record_at(mappings_path(&peer), &theirs).unwrap();
    let listing = fixture.host.sys.join("class/nvme");
    fixture.controller("nvme7", ELSEWHERE, "vol0aaaaaaaaaaaaaaaa", 4096);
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
    let binder = new_binder(&fixture);
    let function = fixture.host.pci(BDF);
    let swap = ahead_of("serial", move || stands(&another, &function));
    let refused = binder.release(std::slice::from_ref(&peer));
    drop(swap);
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
