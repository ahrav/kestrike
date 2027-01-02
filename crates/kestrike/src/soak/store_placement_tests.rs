//! A [`Misplaced`] cause identifies a mount-placement error even when the error kind is `InvalidData`. The store's
//! classifiers map that cause to `Unopened::Other` and a bare `InvalidData` to `Unopened::Records`. During reset,
//! `unguarded` reports a missing watermark mount ID before it reports the staging entry.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;

use super::tests::{first_marks_exchanged, staged, state, under_version};
use super::*;

fn placed(cause: fn(std::ffi::OsString) -> Misplaced) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, cause("shard-1".into()))
}

fn class(unopened: Unopened) -> (&'static str, String) {
    match unopened {
        Unopened::Records(text) => ("records", text),
        Unopened::Other(text) => ("other", text),
    }
}

#[test]
fn a_placement_refusal_is_classed_apart_from_a_refusal_of_the_store_s_records() {
    let other =
        "the file shard-1 stands on another mount (mount ID 812) than its directory (mount ID 640)";
    let unread = "the kernel reports no mount ID for the file shard-1 or for its directory";
    let failed =
        "the mount of the file shard-1 or of its directory could not be read: entity not found";
    let unopened_parent: fn(std::ffi::OsString) -> Misplaced =
        |name| Misplaced::Unread(name, io::ErrorKind::NotFound.into());
    let other_mount: fn(std::ffi::OsString) -> Misplaced = |name| Misplaced::OtherMount {
        name,
        file: 812,
        directory: 640,
    };
    let seen = [
        class(unopened(placed(other_mount), Path::new("store"))),
        class(unopened(placed(Misplaced::NoMountId), Path::new("store"))),
        class(Unopened::unread(&placed(other_mount))),
        class(Unopened::unread(&placed(Misplaced::NoMountId))),
        class(unopened(placed(unopened_parent), Path::new("store"))),
        class(Unopened::unread(&placed(unopened_parent))),
    ];
    assert_eq!(
        seen,
        [
            ("other", format!("soak watermark: {other}; {UNPLACED}")),
            ("other", format!("soak watermark: {unread}; {UNPLACED}")),
            ("other", format!("soak store: {other}; {UNPLACED}")),
            ("other", format!("soak store: {unread}; {UNPLACED}")),
            ("other", format!("soak watermark: {failed}; {UNPLACED}")),
            ("other", format!("soak store: {failed}; {UNPLACED}")),
        ],
        "(the reload's classifier, the load's classifier) over each placement cause"
    );
    let bytes = || io::Error::from(io::ErrorKind::InvalidData);
    assert_eq!(
        [
            class(unopened(bytes(), Path::new("store"))).0,
            class(Unopened::unread(&bytes())).0
        ],
        ["records", "records"],
        "control: `InvalidData` with no placement cause states the file's bytes"
    );
}

#[test]
fn the_reset_s_look_refuses_a_plan_where_the_watermark_s_load_returns_a_placement_refusal() {
    let root = state("look-placement");
    let directory = root.join("store");
    DirBuilder::new().mode(0o700).create(&directory).unwrap();
    staged(
        &directory.join("watermark"),
        &Watermark::default().encode().unwrap(),
    );
    let committed = include_bytes!("../storage/store/fixtures/watermark-v3.marks");
    staged(
        &directory.join("watermark.tmp"),
        &first_marks_exchanged(committed),
    );
    let dir = HeldDir::open(&directory).unwrap();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let store = LocalStore::over(dir.clone(), owner).unwrap();
    let file = |name: &std::ffi::OsStr| {
        let entry = fs::symlink_metadata(dir.at(name)).ok()?;
        Some((entry.dev(), entry.ino()))
    };
    let names = dir.names().unwrap();
    let listed: Vec<_> = names.iter().map(|name| file(name).unwrap()).collect();
    let look = || {
        unguarded(
            &store,
            file("watermark".as_ref()),
            (&names[..], &listed[..]),
            &[],
            "nothing is removed",
        )
    };
    crate::bind::UNREPORTED.set(libc::STATX_MNT_ID);
    let unread = look();
    crate::bind::UNREPORTED.set(0);
    crate::bind::UNREAD.set(Some(libc::EMFILE));
    let closed = look();
    crate::bind::INTERRUPTED.set(crate::bind::OPEN_RETRIES + 1);
    let unpinned = look();
    crate::bind::INTERRUPTED.set(0);
    let read = look();
    drop(store);
    fs::remove_dir_all(&root).unwrap();
    let no_mount_id = "the kernel reports no mount ID for the file watermark or for its directory";
    let no_read = "the mount of the file watermark or of its directory could not be read";
    let kept = "the staging entry \"watermark.tmp\" of its watermark";
    assert_eq!(
        (
            unread.map_err(|line| line.contains(no_mount_id)),
            closed.map_err(|line| line.contains(no_read)),
            unpinned.map_err(|line| line.contains("the watermark's entry cannot be read")),
            read.map_err(|line| line.contains(kept)),
        ),
        (Err(true), Err(true), Err(true), Err(true)),
        "(the look where the load's mount ID is unread names that cause, the look where the mount read \
         fails names that cause, the look whose pin fails names the entry as unread, the look where all \
         are read names the kept stage)"
    );
}

#[test]
fn the_reset_s_look_refuses_a_plan_where_the_staged_watermark_s_mount_comparison_fails() {
    let root = state("look-stage-placement");
    let directory = root.join("store");
    DirBuilder::new().mode(0o700).create(&directory).unwrap();
    let unmarked = Watermark::default().encode().unwrap();
    staged(&directory.join("watermark.tmp"), &unmarked);
    let dir = HeldDir::open(&directory).unwrap();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let store = LocalStore::over(dir.clone(), owner).unwrap();
    let file = |name: &std::ffi::OsStr| {
        let entry = fs::symlink_metadata(dir.at(name)).ok()?;
        Some((entry.dev(), entry.ino()))
    };
    let names = dir.names().unwrap();
    let listed: Vec<_> = names.iter().map(|name| file(name).unwrap()).collect();
    let look = || {
        unguarded(
            &store,
            None,
            (&names[..], &listed[..]),
            &[],
            "nothing is removed",
        )
    };
    crate::bind::UNREAD.set(Some(libc::EMFILE));
    let uncompared = look();
    let took = crate::bind::UNREAD.take().is_none();
    let compared = look();
    let stands = fs::read(directory.join("watermark.tmp")).unwrap() == unmarked;
    drop(store);
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(
        (uncompared, took, compared, stands),
        (
            Err(format!(
                "soak store: an entry of the store directory cannot be held to the directory's mount, and \
                 nothing is removed: the mount of the file watermark.tmp or of its directory could not be read: \
                 Too many open files (os error 24); {UNPLACED}"
            )),
            true,
            Ok(()),
            true
        ),
        "(the look where the stage's mount comparison fails with EMFILE, the stage's open took the fault, \
         control: the look over the same store with no fault, the stage holds its bytes)"
    );
}

#[test]
fn a_log_whose_mount_id_the_kernel_omits_is_refused_at_its_load_and_its_reload_and_keeps_its_bytes()
{
    let root = state("log-no-mount-id");
    let path = root.join("watermark");
    staged(&path, &Watermark::default().encode().unwrap());
    let told = |error: io::Error| (error.kind(), error.to_string());
    let mut log = FileLog::new(path.clone()).unwrap();
    let tells = crate::bind::fixture::watch_tells_a_pin(&path);
    crate::bind::UNREPORTED.set(libc::STATX_MNT_ID);
    let mut unread = None;
    let opened = crate::bind::fixture::data_opened(&path, || {
        unread = Some([log.load().map_err(told), log.reload().map_err(told)]);
    });
    crate::bind::UNREPORTED.set(0);
    let kept = fs::read(&path).unwrap();
    let read = [log.load().map_err(told), log.reload().map_err(told)];
    fs::remove_dir_all(&root).unwrap();
    let refusal = (
        io::ErrorKind::InvalidData,
        "the kernel reports no mount ID for the file watermark or for its directory".to_owned(),
    );
    assert_eq!(
        unread,
        Some([Err(refusal.clone()), Err(refusal)]),
        "(the load, the reload) where the mount ID is unread"
    );
    assert!(tells, "{}", crate::bind::fixture::NO_WATCH);
    assert!(
        !opened,
        "the refused load and reload opened the log for data"
    );
    assert_eq!(kept, Watermark::default().encode().unwrap());
    assert_eq!(
        read,
        [Ok(Watermark::default()), Ok(Watermark::default())],
        "control: (the load, the reload) of the same log once the mount ID is reported"
    );
}

type Fault = &'static std::thread::LocalKey<std::cell::Cell<Option<i32>>>;

fn the_record_stands_under(fault: Fault, name: &str, refused: (io::ErrorKind, bool)) {
    let root = state(name);
    let directory = root.join("store");
    DirBuilder::new().mode(0o700).create(&directory).unwrap();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let mut store = LocalStore::over(HeldDir::open(&directory).unwrap(), owner).unwrap();
    assert_eq!(
        store.write(&key, &Write::Create(b"a".to_vec())),
        Outcome::Committed(Version::FIRST),
        "premise: the record stands"
    );
    let unopened = || fault.set(Some(libc::ENOENT));
    unopened();
    let loaded = store.load(&key);
    let loaded = loaded.map_err(|error| (error.kind(), Misplaced::of(&error).is_some()));
    unopened();
    let read = store.read(&key);
    unopened();
    let created = store.write(&key, &Write::Create(b"b".to_vec()));
    let consumed = fault.take().is_none();
    let stands = store.read(&key).map(|item| item.map(|item| item.value));
    drop(store);
    fs::remove_dir_all(&root).unwrap();
    assert!(consumed, "premise: each call met the failed step");
    assert_eq!(
        (loaded, read, created),
        (
            Err(refused),
            Err(Unavailable),
            Outcome::NotCommitted(Refusal::Unsent),
        ),
        "(the load, the read, a create) where the step returns `NotFound`"
    );
    assert_eq!(
        stands,
        Ok(Some(b"a".to_vec())),
        "the record keeps its value"
    );
}

#[test]
fn a_pin_whose_metadata_read_returns_not_found_leaves_the_record_read_as_standing() {
    let refused = (io::ErrorKind::Other, false);
    the_record_stands_under(&crate::bind::UNEXAMINED, "pin-unexamined", refused);
}

#[test]
fn a_mount_id_read_that_returns_not_found_leaves_the_record_read_as_standing() {
    let refused = (io::ErrorKind::InvalidData, true);
    the_record_stands_under(&crate::bind::UNREAD, "mount-unread", refused);
}

#[test]
fn a_marked_log_whose_read_returns_not_found_keeps_its_marks_at_a_first_run() {
    let root = state("log-unread");
    let directory = root.join("store");
    DirBuilder::new().mode(0o700).create(&directory).unwrap();
    let marks = include_bytes!("../storage/store/fixtures/watermark-v3.marks");
    let path = directory.join("watermark");
    staged(&path, marks);
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let store = LocalStore::over(HeldDir::open(&directory).unwrap(), owner).unwrap();
    crate::storage::store::READ_ERRNO.set(Some(libc::ENOENT));
    let first = seeded(&store, &[shard_of(0)])
        .map(|_| "seeded")
        .map_err(class);
    let consumed = crate::storage::store::READ_ERRNO.take().is_none();
    crate::storage::store::READ_ERRNO.set(Some(libc::ENOENT));
    let reloaded = FileLog::new(path.clone()).unwrap().reload();
    let reloaded = reloaded.map(|_| ()).map_err(|error| error.kind());
    let kept = fs::read(&path).unwrap();
    let marked = FileLog::new(path)
        .unwrap()
        .load()
        .map(|mark| mark != Watermark::default());
    drop(store);
    fs::remove_dir_all(&root).unwrap();
    assert!(
        consumed,
        "premise: the first run's load met the failed read"
    );
    let unread = "soak watermark: the read of the opened log found no entry: No such file or directory (os \
                  error 2)";
    assert_eq!(
        first,
        Err(("other", unread.to_owned())),
        "a first run whose read of the marked log returns `NotFound`"
    );
    assert_eq!(
        reloaded,
        Err(io::ErrorKind::Other),
        "a reload whose read of the marked log returns `NotFound`"
    );
    assert!(kept == marks, "the marked log keeps its bytes");
    assert_eq!(
        marked.ok(),
        Some(true),
        "the log loads its marks once the read succeeds"
    );
}

#[test]
fn a_shard_record_s_placement_refusal_returns_ahead_of_a_watermark_of_an_unread_version() {
    let root = state("log-unread-version");
    let directory = root.join("store");
    DirBuilder::new().mode(0o700).create(&directory).unwrap();
    let unread = under_version(&Watermark::default().encode().unwrap(), 1);
    staged(&directory.join("watermark"), &unread);
    staged(&directory.join("shard-1"), b"no whole record");
    let shown = directory.canonicalize().unwrap().join("watermark");
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let store = LocalStore::over(HeldDir::open(&directory).unwrap(), owner).unwrap();
    let located = seeded(&store, &[shard_of(0)])
        .map(|_| "seeded")
        .map_err(class);
    crate::bind::UNREAD.set(Some(libc::EIO));
    let unplaced = seeded(&store, &[shard_of(0)])
        .map(|_| "seeded")
        .map_err(class);
    let consumed = crate::bind::UNREAD.take().is_none();
    drop(store);
    fs::remove_dir_all(&root).unwrap();
    assert!(
        consumed,
        "premise: the shard record's open met the failed mount read"
    );
    let version = "format version 1, this build reads versions 2 and 3";
    assert_eq!(
        located,
        Err((
            "other",
            format!("soak watermark {}: {version}; {WRITER}", shown.display())
        )),
        "control: the open where the shard record's bytes hold no whole record"
    );
    let mount = "the mount of the file shard-1 or of its directory could not be read: Input/output error (os \
                 error 5)";
    assert_eq!(
        unplaced,
        Err(("other", format!("soak store: {mount}; {UNPLACED}"))),
        "the open where the shard record's mount read fails"
    );
}

/// A failed log load leaves the watermarks unknown, so the open returns `Unopened::Other`.
#[test]
fn an_undecodable_shard_record_beside_a_watermark_whose_read_returns_eio_answers_other() {
    let root = state("log-eio");
    let directory = root.join("store");
    DirBuilder::new().mode(0o700).create(&directory).unwrap();
    let marks = include_bytes!("../storage/store/fixtures/watermark-v3.marks");
    let path = directory.join("watermark");
    staged(&path, marks);
    staged(&directory.join("shard-1"), b"no whole record");
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let store = LocalStore::over(HeldDir::open(&directory).unwrap(), owner).unwrap();
    let loaded = seeded(&store, &[shard_of(0)])
        .map(|_| "seeded")
        .map_err(class);
    crate::storage::store::READ_ERRNO.set(Some(libc::EIO));
    let failed = seeded(&store, &[shard_of(0)])
        .map(|_| "seeded")
        .map_err(class);
    let consumed = crate::storage::store::READ_ERRNO.take().is_none();
    let kept = fs::read(&path).unwrap();
    drop(store);
    fs::remove_dir_all(&root).unwrap();
    assert!(
        consumed,
        "premise: the open's load of the log met the failed read"
    );
    assert_eq!(
        loaded,
        Err((
            "records",
            format!("soak store: invalid data; {UNREAD_RECORD}")
        )),
        "control: beside a log that loads, the shard record's own refusal"
    );
    assert_eq!(
        failed,
        Err((
            "other",
            "soak watermark: Input/output error (os error 5)".to_owned()
        )),
        "beside a log whose read returns `EIO`"
    );
    assert!(kept == marks, "the log keeps its bytes");
}
