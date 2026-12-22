//! [`LocalStore::open`] returns a record file only when its mount ID matches the held store directory's mount ID.
//! A refused record's row lists the slot steps its calls reached, because the refusal must precede every slot
//! write and sync.

use std::cell::RefCell;
use std::fs::{self, DirBuilder, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::super::*;
use super::{owner, state};
use crate::bind::configfs_pin_tests::{
    MOUNT_FAILED, NO_MOUNT, in_a_copy_by, mount_code, own_user_namespace,
};
use crate::bind::fixture::{not_run, run_body};

const DEADLINE: Duration = Duration::from_secs(60);
const STOP: Duration = Duration::from_secs(10);
const NO_STORE: i32 = 50;
const NO_REPORT: i32 = 51;
const NO_PLACE: i32 = 52;

const OTHER_MOUNT: &str = "stands on another mount than the store directory";
const NO_MOUNT_ID: &str = "the kernel reports no mount ID for the record file";
const REFUSED_MOUNT: &str = "this host refuses a mount in a user and mount namespace";

type Answer = Result<Option<(u64, String)>, (io::ErrorKind, String)>;

fn key(shard: u32) -> Key {
    Key::Shard(Shard::new(shard).unwrap())
}

fn answered(read: &Answer, wrote: Outcome, loaded: &Answer) -> String {
    format!("read {read:?}, exact write {wrote:?}, load {loaded:?}")
}

fn answers(store: &mut LocalStore, shard: u32) -> (String, Vec<SlotStep>) {
    let key = key(shard);
    let heard = Rc::new(RefCell::new(Vec::new()));
    let steps = Rc::clone(&heard);
    SLOT_STEPS.set(Some(Box::new(move |_, step| {
        steps.borrow_mut().push(step);
        Ok(())
    })));
    let told = |error: io::Error| (error.kind(), error.to_string());
    let held = |item: Option<Item>| {
        item.map(|item| (item.version.get(), String::from_utf8(item.value).unwrap()))
    };
    let read = store.read_settled(&key).map(held).map_err(told);
    let exact = Write::Exact {
        expect: Version::FIRST,
        value: b"next".to_vec(),
    };
    let wrote = store.write(&key, &exact);
    let loaded = store.load(&store.path(&key)).map(held).map_err(told);
    drop(SLOT_STEPS.take());
    (answered(&read, wrote, &loaded), heard.take())
}

fn refused(what: &str, store: &mut LocalStore, shard: u32) -> String {
    let (answers, steps) = answers(store, shard);
    format!("{what}: {answers}; slot steps {steps:?}")
}

fn admitted(what: &str, store: &mut LocalStore, shard: u32) -> String {
    let (answers, steps) = answers(store, shard);
    format!("{what}: {answers}; slot steps heard: {}", !steps.is_empty())
}

fn taken(value: &str) -> String {
    answered(
        &Ok(Some((1, value.to_owned()))),
        Outcome::Committed(Version::FIRST.next().unwrap()),
        &Ok(Some((2, "next".to_owned()))),
    )
}

fn untaken(why: String) -> String {
    let refusal: Answer = Err((io::ErrorKind::InvalidData, why));
    answered(&refusal, Outcome::NotCommitted(Refusal::Unsent), &refusal)
}

fn stores(name: &str) -> PathBuf {
    let root = state(name);
    let made = |dir: &str, records: &[(u32, &str)]| {
        let dir = root.join(dir);
        DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let mut store = LocalStore::over(HeldDir::open(&dir).unwrap(), owner()).unwrap();
        for &(shard, value) in records {
            assert_eq!(
                store.write(&key(shard), &Write::Create(value.as_bytes().to_vec())),
                Outcome::Committed(Version::FIRST),
                "premise: the store creates the record of shard {shard}"
            );
        }
    };
    made("store", &[(1, "a"), (2, "b"), (3, "c")]);
    made("other", &[(1, "z")]);
    DirBuilder::new()
        .mode(0o700)
        .create(root.join("view"))
        .unwrap();
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(root.join("other/lock"))
        .unwrap();
    root
}

fn over(dir: &Path) -> Result<LocalStore, i32> {
    let held = HeldDir::open(dir).map_err(|_| NO_STORE)?;
    LocalStore::over(held, owner()).map_err(|_| NO_STORE)
}

fn mount_of(dir: &Path) -> Result<u64, i32> {
    let held = HeldDir::open(dir).map_err(|_| NO_PLACE)?;
    Place::of(&held.0)
        .map(|place| place.mount)
        .map_err(|_| NO_PLACE)
}

fn files_at_record_names(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let (store, other) = (root.join("store"), root.join("other"));
    mount_code(
        &other.join("shard-1"),
        &store.join("shard-1"),
        c"",
        libc::MS_BIND,
    )?;
    mount_code(
        &other.join("lock"),
        &store.join("shard-2"),
        c"",
        libc::MS_BIND,
    )?;
    let mut held = over(&store)?;
    let mut rows = vec![
        admitted("a record on the store directory's mount", &mut held, 3),
        refused("another store's record mounted at shard-1", &mut held, 1),
        refused("an empty private file mounted at shard-2", &mut held, 2),
    ];
    drop(held);
    let volume = VolumeId::new("vol-0a").unwrap();
    let dir = HeldDir::open(&store).map_err(|_| NO_STORE)?;
    let run = open_in(dir, owner(), &volume, Reach::Shared).map(|_| "opened");
    rows.push(format!("a run over the store: {run:?}"));
    Ok(rows)
}

fn directory_behind_mounts(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let (store, view) = (root.join("store"), root.join("view"));
    mount_code(&store, &view, c"", libc::MS_BIND)?;
    let bound = mount_of(&view)? != mount_of(&store)?;
    let through = admitted(
        "a record of a store directory held through a bind at a second path",
        &mut over(&view)?,
        1,
    );
    mount_code(&store, &store, c"", libc::MS_BIND)?;
    let point = mount_of(&store)? != mount_of(root)?;
    let inside = admitted(
        "a record of a store directory that is a mount point",
        &mut over(&store)?,
        2,
    );
    Ok(vec![
        format!("premise: the bind at a second path stands on a mount of its own: {bound}"),
        through,
        format!("premise: the store directory stands on another mount than its parent: {point}"),
        inside,
    ])
}

fn reported(root: &Path, rows: fn(&Path) -> Result<Vec<String>, i32>) -> i32 {
    let rows = match rows(root) {
        Ok(rows) => rows,
        Err(code) => return code,
    };
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(root.join("report"))
        .and_then(|mut report| io::Write::write_all(&mut report, rows.join("\n").as_bytes()));
    match written {
        Ok(()) => 0,
        Err(_) => NO_REPORT,
    }
}

fn rows_of(root: &Path, rows: fn(&Path) -> Result<Vec<String>, i32>) -> Option<Vec<String>> {
    let until = Instant::now() + (DEADLINE - STOP);
    let code = in_a_copy_by(until, || reported(root, rows));
    let report = fs::read_to_string(root.join("report"));
    match code {
        0 => Some(report.unwrap().lines().map(str::to_owned).collect()),
        NO_MOUNT => None,
        MOUNT_FAILED => panic!("premise: a mount fails with an error other than a refusal"),
        NO_STORE => panic!("premise: the store directory opens and locks in the copy's namespace"),
        NO_PLACE => panic!("premise: a directory's mount ID reads in the copy's namespace"),
        NO_REPORT => panic!("premise: the copy writes its report"),
        _ => panic!("the copy exited {code}"),
    }
}

/// Another store's record and an empty file of mode 0600 each pass the record admission by type, owner, mode,
/// link count and length, so the mount ID alone separates them from the record whose name they cover. The
/// refusal precedes the settling read's write-back, the exact-version write's slot write and each data sync.
#[test]
fn a_file_mounted_at_a_record_s_name_is_refused_ahead_of_every_slot_step() {
    run_body(
        "soak::store::tests::record_mount::a_file_mounted_at_a_record_s_name_is_refused_ahead_of_every_slot_step",
        DEADLINE,
        || {
            let root = stores("record-mount");
            let sources = ["shard-1", "lock"].map(|name| root.join("other").join(name));
            let before = sources.each_ref().map(|source| fs::read(source).unwrap());
            let seen = rows_of(&root, files_at_record_names);
            let after = sources.each_ref().map(|source| fs::read(source).unwrap());
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            let mounted = |name: &str| untaken(format!("the record file {name} {OTHER_MOUNT}"));
            assert_eq!(
                seen,
                [
                    format!(
                        "a record on the store directory's mount: {}; slot steps heard: true",
                        taken("c")
                    ),
                    format!(
                        "another store's record mounted at shard-1: {}; slot steps []",
                        mounted("shard-1")
                    ),
                    format!(
                        "an empty private file mounted at shard-2: {}; slot steps []",
                        mounted("shard-2")
                    ),
                    format!(
                        "a run over the store: Err(\"soak store: the record file shard-1 {OTHER_MOUNT}\")"
                    ),
                ],
                "each file mounted at the name of a record is refused with the mount named and no slot step \
                 heard"
            );
            assert!(before == after, "each mounted file keeps its bytes");
        },
    );
}

/// The store compares each record's mount ID with its held directory descriptor's mount ID. The IDs match both
/// when the store opens the directory through a bind mount and when the directory is a mount point.
#[test]
fn a_record_of_a_store_directory_behind_a_mount_is_admitted() {
    run_body(
        "soak::store::tests::record_mount::a_record_of_a_store_directory_behind_a_mount_is_admitted",
        DEADLINE,
        || {
            let root = stores("record-directory-mount");
            let seen = rows_of(&root, directory_behind_mounts);
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            assert_eq!(
                seen,
                [
                    "premise: the bind at a second path stands on a mount of its own: true"
                        .to_owned(),
                    format!(
                        "a record of a store directory held through a bind at a second path: {}; slot \
                         steps heard: true",
                        taken("a")
                    ),
                    "premise: the store directory stands on another mount than its parent: true"
                        .to_owned(),
                    format!(
                        "a record of a store directory that is a mount point: {}; slot steps heard: true",
                        taken("b")
                    ),
                ],
                "a record on the mount of the held store directory is admitted behind each mount of the \
                 directory"
            );
        },
    );
}

#[test]
fn a_record_whose_mount_id_the_kernel_omits_is_refused_ahead_of_every_slot_step() {
    let root = stores("record-no-mount-id");
    let mut store = over(&root.join("store")).unwrap();
    crate::bind::UNREPORTED.set(libc::STATX_MNT_ID);
    let omitted = refused("a record whose mount ID is omitted", &mut store, 1);
    crate::bind::UNREPORTED.set(0);
    let given = admitted("the record once its mount ID is reported", &mut store, 1);
    drop(store);
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(
        [omitted, given],
        [
            format!(
                "a record whose mount ID is omitted: {}; slot steps []",
                untaken(format!("{NO_MOUNT_ID} shard-1 or for the store directory"))
            ),
            format!(
                "the record once its mount ID is reported: {}; slot steps heard: true",
                taken("a")
            ),
        ],
        "a record whose mount ID the kernel omits is refused with the cause named and no slot step heard"
    );
}
