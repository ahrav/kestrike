//! A [`Misplaced`] cause identifies a mount-placement error even when the error kind is `InvalidData`. The store's
//! classifiers map that cause to `Unopened::Other` and a bare `InvalidData` to `Unopened::Records`. During reset,
//! `unguarded` reports a missing watermark mount ID before it reports the staging entry.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;

use super::tests::state;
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

fn written(path: &Path, bytes: &[u8]) {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap();
}

#[test]
fn a_placement_refusal_is_classed_apart_from_a_refusal_of_the_store_s_records() {
    let other = "the file shard-1 stands on another mount than its directory";
    let unread = "the kernel reports no mount ID for the file shard-1 or for its directory";
    let seen = [
        class(unopened(placed(Misplaced::OtherMount))),
        class(unopened(placed(Misplaced::NoMountId))),
        class(Unopened::unread(
            "soak store",
            &placed(Misplaced::OtherMount),
        )),
        class(Unopened::unread(
            "soak store",
            &placed(Misplaced::NoMountId),
        )),
    ];
    assert_eq!(
        seen,
        [
            ("other", format!("soak watermark: {other}")),
            ("other", format!("soak watermark: {unread}")),
            ("other", format!("soak store: {other}")),
            ("other", format!("soak store: {unread}")),
        ],
        "(the reload's classifier, the load's classifier) over each placement cause"
    );
    let bytes = || io::Error::from(io::ErrorKind::InvalidData);
    assert_eq!(
        [
            class(unopened(bytes())).0,
            class(Unopened::unread("soak store", &bytes())).0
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
    written(
        &directory.join("watermark"),
        &Watermark::default().encode().unwrap(),
    );
    let stage = include_bytes!("../storage/store/fixtures/watermark-v3.marks");
    written(&directory.join("watermark.tmp"), stage);
    let dir = HeldDir::open(&directory).unwrap();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let store = LocalStore::over(dir.clone(), owner).unwrap();
    let file = |name: &str| {
        let entry = fs::symlink_metadata(dir.at(name)).ok()?;
        Some((entry.dev(), entry.ino()))
    };
    let names = dir.names().unwrap();
    let listed: Vec<_> = names.iter().map(|name| file(name).unwrap()).collect();
    let look = || unguarded(&store, file("watermark"), (&names[..], &listed[..]), &[]);
    crate::bind::UNREPORTED.set(libc::STATX_MNT_ID);
    let unread = look();
    crate::bind::UNREPORTED.set(0);
    let read = look();
    drop(store);
    fs::remove_dir_all(&root).unwrap();
    let no_mount_id = "the kernel reports no mount ID for the file watermark or for its directory";
    let kept = "the staging entry \"watermark.tmp\" of its watermark";
    assert_eq!(
        (
            unread.map_err(|line| line.contains(no_mount_id)),
            read.map_err(|line| line.contains(kept)),
        ),
        (Err(true), Err(true)),
        "(the look where the load's mount ID is unread names that cause, the look where it is read names \
         the kept stage)"
    );
}

#[test]
fn a_log_whose_mount_id_the_kernel_omits_is_refused_at_its_load_and_its_reload_and_keeps_its_bytes()
{
    let root = state("log-no-mount-id");
    let path = root.join("watermark");
    written(&path, &Watermark::default().encode().unwrap());
    let told = |error: io::Error| (error.kind(), error.to_string());
    let mut log = FileLog::new(path.clone()).unwrap();
    crate::bind::UNREPORTED.set(libc::STATX_MNT_ID);
    let unread = [log.load().map_err(told), log.reload().map_err(told)];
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
        [Err(refusal.clone()), Err(refusal)],
        "(the load, the reload) where the mount ID is unread"
    );
    assert_eq!(kept, Watermark::default().encode().unwrap());
    assert_eq!(
        read,
        [Ok(Watermark::default()), Ok(Watermark::default())],
        "control: (the load, the reload) of the same log once the mount ID is reported"
    );
}

#[test]
fn a_parent_directory_whose_open_returns_not_found_leaves_the_record_read_as_standing() {
    let root = state("parent-unopened");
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
    let unopened = || crate::bind::UNOPENED.set(Some(libc::ENOENT));
    unopened();
    let loaded = store.load(&store.path(&key));
    let loaded = loaded.map_err(|error| (error.kind(), Misplaced::of(&error).is_some()));
    unopened();
    let read = store.read(&key);
    unopened();
    let created = store.write(&key, &Write::Create(b"b".to_vec()));
    let consumed = crate::bind::UNOPENED.take().is_none();
    let stands = store.read(&key).map(|item| item.map(|item| item.value));
    drop(store);
    fs::remove_dir_all(&root).unwrap();
    assert!(consumed, "premise: each call met the parent's failed open");
    assert_eq!(
        (loaded, read, created),
        (
            Err((io::ErrorKind::InvalidData, true)),
            Err(Unavailable),
            Outcome::NotCommitted(Refusal::Unsent),
        ),
        "(the load, the read, a create) where the parent directory's open returns `NotFound`"
    );
    assert_eq!(
        stands,
        Ok(Some(b"a".to_vec())),
        "the record keeps its value"
    );
}
