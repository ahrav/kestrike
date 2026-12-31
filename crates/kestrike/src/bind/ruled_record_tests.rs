//! Bind and release check mappings record ownership and permissions.

use std::cell::Cell;
use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::behind_open::{Opened, STAND_IN_READ};
use super::binder::{
    BindError, Binder, PathFault, StateDirFault, StateDirRefusal, Trusted, Unruled, mappings_path,
    owned,
};
use super::binder_tests::{
    SECONDARY_BDF, bind_eni, kernel_logs, new_binder, observed, request, untouched,
};
use super::fixture::{ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, euid, not_run};
use super::held_directory::HeldDirectory;
use super::lock::{STAND_IN_OVERFLOW, overflow_uid};
use super::mappings::{MAPPINGS_NAME, Mappings, MappingsError};
use super::replay_control::ahead_of;

pub(super) fn mode(path: &Path, bits: u32) {
    fs::set_permissions(path, Permissions::from_mode(bits)).unwrap();
}

/// The rule's refusal that `result` carries, where it carries one.
pub(super) fn unruled<T>(result: &Result<T, BindError>) -> Option<Unruled> {
    match result {
        Err(BindError::Mappings(MappingsError::Io(error))) => Unruled::of(error).cloned(),
        _ => None,
    }
}

/// The rule's refusal of the file at `path`, which the case's own user owns, at `mode`.
pub(super) fn refusal(path: PathBuf, mode: u32) -> Option<Unruled> {
    let owner = euid();
    Some(Unruled { path, owner, mode })
}

fn bound() -> (Fixture, Binder<FakeKernel>, PathBuf, Vec<u8>) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, Some(VOLUME), &FakeMetadata::new()).unwrap();
    mode(&fixture.state_dir(), 0o755);
    let record = mappings_path(&fixture.state_dir());
    let bytes = fs::read(&record).unwrap();
    (fixture, binder, record, bytes)
}

fn format_4(text: &str) -> String {
    let (format, fields) = text.split_once('\n').unwrap();
    assert_eq!(format, "format=5", "premise: a bind writes format 5");
    let kept: String = (fields.split_inclusive('\n'))
        .filter(|line| !line.starts_with("nvme.mark=") && !line.starts_with("eni.mark="))
        .collect();
    format!("format=4\n{kept}")
}

/// Retrying each record at 0600 isolates the mode as the cause of refusal.
#[test]
fn a_release_refuses_its_record_that_its_group_or_others_can_write_and_changes_nothing() {
    let mut wrong = Vec::new();
    for (unmarked, bits) in [
        (false, 0o666),
        (false, 0o620),
        (false, 0o602),
        (true, 0o666),
    ] {
        let (fixture, binder, record, written) = bound();
        let text = String::from_utf8(written).unwrap();
        let text = if unmarked { format_4(&text) } else { text };
        fs::write(&record, &text).unwrap();
        mode(&record, bits);
        let before = kernel_logs(&binder);
        let released = binder.release(&[]);
        let line = released
            .as_ref()
            .map_or_else(ToString::to_string, |_| String::new());
        let named = format!("owner: {}, mode: {bits:04o} }}", euid());
        let told = line.contains(record.to_str().unwrap()) && line.contains(&named);
        let refused = unruled(&released) == refusal(record.clone(), bits);
        let still = kernel_logs(&binder) == before
            && observed(&fixture, ENI_BDF).0.as_deref() == Some("vfio-pci")
            && fs::read_to_string(&record).ok().as_ref() == Some(&text)
            && fs::metadata(&record).unwrap().mode() & 0o7777 == bits;
        mode(&record, 0o600);
        let admitted = binder.release(&[]).is_ok() && !record.exists();
        if !(refused && told && still && admitted) {
            wrong.push((unmarked, bits, refused, told, still, admitted, line));
        }
    }
    assert!(
        wrong.is_empty(),
        "(format 4, mode, the refusal names file, owner and mode, its line does, nothing changed, the release at 0600): {wrong:?}"
    );
}

#[test]
fn a_release_refuses_a_record_of_mode_0600_whose_owner_reads_as_the_overflow_user() {
    let (fixture, binder, record, written) = bound();
    let stand_in = fixture.root.join("overflowuid");
    fs::write(&stand_in, format!("{}\n", euid())).unwrap();
    let before = kernel_logs(&binder);
    let ahead = ahead_of("readRecord", move || STAND_IN_OVERFLOW.set(Some(stand_in)));
    let released = binder.release(&[]);
    STAND_IN_OVERFLOW.set(None);
    drop(ahead);
    assert_eq!(
        unruled(&released),
        refusal(record.clone(), 0o600),
        "{released:?}"
    );
    assert_eq!(kernel_logs(&binder), before);
    assert_eq!(fs::read(&record).unwrap(), written);
    binder.release(&[]).unwrap();
}

#[test]
fn the_rule_admits_root_and_the_directory_s_owner_and_no_other_writer() {
    let (user, overflow) = (euid(), overflow_uid().unwrap());
    let free = |uid: &u32| ![0, user, overflow].contains(uid);
    let another = [4242, 4243, 4244, 4245].into_iter().find(free).unwrap();
    for bits in [0o755, 0o700, 0o750] {
        let trusted = Trusted::of_directory(another, bits).unwrap();
        let Ok(trusted) = trusted else {
            panic!("a directory of user {another} at mode {bits:04o} is refused");
        };
        let admitted = [another, 0, user, overflow].map(|uid| trusted.admits(uid));
        assert_eq!(admitted, [true, true, false, false], "mode {bits:04o}");
    }
    for bits in [0o775, 0o757, 0o1777, 0o720] {
        let refused = Trusted::of_directory(another, bits).unwrap().err();
        assert_eq!(refused, Some(PathFault::Writable(bits)));
    }
    let unmapped = Trusted::of_directory(overflow, 0o700).unwrap().err();
    assert_eq!(unmapped, Some(PathFault::Overflow(overflow)));
    let fixture = Fixture::new(4096);
    let file = fixture.root.join("record");
    fs::write(&file, "").unwrap();
    let own = Trusted::read(user).unwrap();
    for (bits, admitted) in [
        (0o600, true),
        (0o644, true),
        (0o400, true),
        (0o660, false),
        (0o606, false),
    ] {
        mode(&file, bits);
        let entry = fs::metadata(&file).unwrap();
        assert_eq!(owned(&entry, own), admitted, "mode {bits:04o}");
    }
    mode(&file, 0o600);
    let entry = fs::metadata(&file).unwrap();
    let other = Trusted::read(another).unwrap();
    assert!(!owned(&entry, other), "a record of another user");
}

#[test]
fn the_users_of_a_held_directory_s_record_are_root_and_the_directory_s_owner() {
    let user = euid();
    let fixture = Fixture::new(4096);
    let own = HeldDirectory::open(&fixture.root).unwrap();
    let trusted = Trusted::of_held(&own).unwrap();
    assert_eq!([user, 0].map(|uid| trusted.admits(uid)), [true, true]);
    let root = HeldDirectory::open(Path::new("/")).unwrap();
    let owner = root.metadata().unwrap().uid();
    if user == 0 || owner == user {
        not_run("this user is root or owns `/`, so `/` is no directory of another user's");
        return;
    }
    let trusted = Trusted::of_held(&root).unwrap();
    let admitted = [owner, 0, user].map(|uid| trusted.admits(uid));
    let mapped = owner != overflow_uid().unwrap();
    assert_eq!(admitted, [mapped, true, false], "/ is user {owner}'s");
}

fn other_record(fixture: &Fixture) -> (PathBuf, PathBuf) {
    let other = fixture.root.join("owner-2");
    fs::create_dir(&other).unwrap();
    mode(&other, 0o755);
    let mut client = super::mappings_tests::sample(None);
    client.nvme = None;
    let mut elsewhere = super::mappings_tests::eni(1);
    elsewhere.eni.bdf = SECONDARY_BDF.into();
    client.eni = Some(elsewhere);
    let record = mappings_path(&other);
    client.write(&record).unwrap();
    (other, record)
}

#[test]
fn a_release_refuses_beside_another_owner_s_record_that_its_group_or_others_can_write() {
    for names in [false, true] {
        let (fixture, binder, own, written) = bound();
        let (other, record) = other_record(&fixture);
        if names {
            fs::write(&record, &written).unwrap();
        }
        mode(&record, 0o666);
        let before = kernel_logs(&binder);
        let released = binder.release(std::slice::from_ref(&other));
        assert_eq!(
            unruled(&released),
            refusal(record.clone(), 0o666),
            "names {names}: {released:?}"
        );
        assert_eq!(kernel_logs(&binder), before, "names {names}");
        assert_eq!(fs::read(&own).unwrap(), written, "names {names}");
        mode(&record, 0o644);
        let read = binder.release(std::slice::from_ref(&other));
        match names {
            true => assert!(
                matches!(read, Err(BindError::OtherOwner { .. })),
                "{read:?}"
            ),
            false => assert!(read.is_ok(), "{read:?}"),
        }
    }
}

#[test]
fn a_bind_refuses_beside_another_owner_s_record_that_its_group_or_others_can_write() {
    for names in [false, true] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let metadata = FakeMetadata::new();
        let (other, record) = other_record(&fixture);
        if names {
            bind_eni(&binder, None, &metadata).unwrap();
            fs::copy(mappings_path(&fixture.state_dir()), &record).unwrap();
            binder.release(&[]).unwrap();
        }
        mode(&record, 0o666);
        let manifest = Fixture::manifest_of(&fixture.host);
        let others = [other];
        let [writes, _, solicits, _] = kernel_logs(&binder);
        let consulted = binder.bind(&request(false, true, &metadata, &manifest, &others));
        assert_eq!(
            unruled(&consulted),
            refusal(record.clone(), 0o666),
            "names {names}: {consulted:?}"
        );
        let [written, _, solicited, _] = kernel_logs(&binder);
        assert_eq!((written, solicited), (writes, solicits), "names {names}");
        assert!(!mappings_path(&fixture.state_dir()).exists());
        assert_eq!(names, !untouched(&binder), "premise: the earlier bind");
        mode(&record, 0o644);
        let read = binder.bind(&request(false, true, &metadata, &manifest, &others));
        match names {
            true => assert!(
                matches!(read, Err(BindError::OtherOwner { .. })),
                "{read:?}"
            ),
            false => assert!(read.is_ok(), "{read:?}"),
        }
    }
}

#[test]
fn a_release_reads_no_record_of_another_owner_s_directory_that_its_group_or_others_can_write() {
    for bits in [0o775, 0o757] {
        let (fixture, binder, own, written) = bound();
        let (other, record) = other_record(&fixture);
        fs::write(&record, &written).unwrap();
        mode(&other, bits);
        let before = kernel_logs(&binder);
        let released = binder.release(std::slice::from_ref(&other));
        let Err(BindError::Mappings(MappingsError::Io(error))) = &released else {
            panic!("mode {bits:04o}: {released:?}");
        };
        let refused = StateDirRefusal::of(error).expect("the directory's refusal");
        assert_eq!(refused.path(), other, "mode {bits:04o}");
        let fault = refused.fault();
        assert!(
            matches!(fault, StateDirFault::Untrusted(PathFault::Writable(found)) if *found == bits),
            "{fault:?}"
        );
        assert_eq!(refused.held(), Some((euid(), bits)), "mode {bits:04o}");
        assert_eq!(kernel_logs(&binder), before, "mode {bits:04o}");
        assert_eq!(fs::read(&own).unwrap(), written, "mode {bits:04o}");
        mode(&other, 0o755);
        let read = binder.release(std::slice::from_ref(&other));
        assert!(
            matches!(read, Err(BindError::OtherOwner { .. })),
            "{read:?}"
        );
    }
}

#[test]
fn a_release_judges_the_file_it_opened_where_the_record_is_exchanged_around_the_open() {
    for step in ["readRecord", "consultRead"] {
        let (fixture, binder, own, written) = bound();
        let (other, others_record) = other_record(&fixture);
        let record = match step {
            "readRecord" => own.clone(),
            _ => others_record,
        };
        let (planted, aside) = (fixture.root.join("planted"), fixture.root.join("aside"));
        fs::copy(&record, &planted).unwrap();
        mode(&planted, 0o666);
        mode(&record, 0o600);
        let exchanges = Rc::new(Cell::new(0));
        let (name, kept, count) = (record.clone(), aside.clone(), Rc::clone(&exchanges));
        let ahead = ahead_of(step, move || {
            fs::rename(&name, &kept).unwrap();
            fs::rename(&planted, &name).unwrap();
            count.set(1);
        });
        let (name, count) = (record.clone(), Rc::clone(&exchanges));
        STAND_IN_READ.set(Some(Box::new(move |operation, opened| {
            let named =
                matches!(opened, Opened::Named(named) if named.to_str() == Some(MAPPINGS_NAME));
            if operation == "fstat" && named && count.get() == 1 {
                fs::rename(&aside, &name).unwrap();
                count.set(2);
            }
            None
        })));
        let before = kernel_logs(&binder);
        let released = binder.release(std::slice::from_ref(&other));
        STAND_IN_READ.set(None);
        drop(ahead);
        assert_eq!(exchanges.get(), 2, "premise: both exchanges ran at {step}");
        assert_eq!(
            unruled(&released),
            refusal(record.clone(), 0o666),
            "{step}: {released:?}"
        );
        assert_eq!(kernel_logs(&binder), before, "{step}");
        assert_eq!(fs::read(&own).unwrap(), written, "{step}");
        assert_eq!(fs::metadata(&record).unwrap().mode() & 0o7777, 0o600);
        assert!(Mappings::read(&record).is_ok(), "{step}");
        binder.release(std::slice::from_ref(&other)).unwrap();
    }
}
