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

const OTHER_MOUNT: &str = "stands on another mount than its directory";
const NO_MOUNT_ID: &str = "the kernel reports no mount ID for the file";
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
    rows.push(format!("a run over the store: {:?}", run_over(&store)));
    Ok(rows)
}

fn run_over(dir: &Path) -> Result<&'static str, String> {
    let volume = VolumeId::new("vol-0a").unwrap();
    let held = HeldDir::open(dir).map_err(|error| error.to_string())?;
    open_in(held, owner(), &volume, Reach::Shared).map(|_| "opened")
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
            let mounted = |name: &str| untaken(format!("the file {name} {OTHER_MOUNT}"));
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
                        "a run over the store: Err(\"soak store: the file shard-1 {OTHER_MOUNT}\")"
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
                untaken(format!("{NO_MOUNT_ID} shard-1 or for its directory"))
            ),
            format!(
                "the record once its mount ID is reported: {}; slot steps heard: true",
                taken("a")
            ),
        ],
        "a record whose mount ID the kernel omits is refused with the cause named and no slot step heard"
    );
}

fn record_under_covered_descriptors(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let decoy = root.join("other/shard-1");
    let held = crate::bind::HeldDirectory::open(&root.join("store")).map_err(|_| NO_STORE)?;
    let served = || -> Result<Result<bool, (io::ErrorKind, String)>, i32> {
        let opened = held.regular_placed(std::ffi::OsStr::new("shard-1"), false);
        let read = opened.and_then(|mut file| {
            let mut bytes = Vec::new();
            io::Read::read_to_end(&mut file, &mut bytes).map(|_| bytes)
        });
        let other = fs::read(&decoy).map_err(|_| NO_STORE)?;
        Ok(read
            .map(|bytes| bytes == other)
            .map_err(|error| (error.kind(), error.to_string())))
    };
    let plain = served()?;
    let descriptors = Path::new("/proc/thread-self/fd");
    mount_code(Path::new("none"), descriptors, c"tmpfs", 0)?;
    for descriptor in 0..256 {
        std::os::unix::fs::symlink(&decoy, descriptors.join(descriptor.to_string()))
            .map_err(|_| NO_REPORT)?;
    }
    let covered = served()?;
    Ok(vec![
        format!(
            "the open returned the other store's bytes, under the kernel's descriptor directory: {plain:?}"
        ),
        format!(
            "the open returned the other store's bytes, under a link at each descriptor number: {covered:?}"
        ),
    ])
}

#[test]
fn a_record_reopened_under_a_covered_descriptor_directory_is_refused() {
    run_body(
        "soak::store::tests::record_mount::a_record_reopened_under_a_covered_descriptor_directory_is_refused",
        DEADLINE,
        || {
            let root = stores("record-descriptor-cover");
            let seen = rows_of(&root, record_under_covered_descriptors);
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            let reached = "the mount of the file shard-1 or of its directory could not be read: the reopen \
                           through /proc/thread-self/fd reached another file than the pinned entry";
            assert_eq!(
                seen,
                [
                    "the open returned the other store's bytes, under the kernel's descriptor directory: \
                     Ok(false)"
                        .to_owned(),
                    format!(
                        "the open returned the other store's bytes, under a link at each descriptor number: \
                         Err((InvalidData, {reached:?}))"
                    ),
                ],
                "a reopen that reaches another file than the pinned record is refused with the cause named"
            );
        },
    );
}

fn logs(name: &str) -> PathBuf {
    let root = state(name);
    let [store, other, swept] = ["store", "other", "swept"].map(|dir| root.join(dir));
    for dir in [&store, &other, &swept] {
        DirBuilder::new().mode(0o700).create(dir).unwrap();
    }
    assert_eq!(
        [&store, &store, &store, &other].map(|dir| run_over(dir)),
        [(); 4].map(|()| Ok("opened")),
        "premise: three runs over one store and one run over the other"
    );
    super::staged(&swept.join("watermark"), b"");
    let marks = fs::read(other.join("watermark")).unwrap();
    super::staged(&swept.join("watermark.tmp"), &marks);
    root
}

fn file_at_the_watermark_s_name(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let [store, other, swept] = ["store", "other", "swept"].map(|dir| root.join(dir));
    let log = other.join("watermark");
    mount_code(&log, &store.join("watermark"), c"", libc::MS_BIND)?;
    mount_code(&log, &swept.join("watermark"), c"", libc::MS_BIND)?;
    let told = |error: io::Error| (error.kind(), error.to_string());
    let loaded = |path: PathBuf| {
        let log = FileLog::new(path).and_then(|log| log.load());
        log.map(|_| "loaded").map_err(told)
    };
    let reloaded = |path: PathBuf| {
        let log = FileLog::new(path).and_then(|mut log| log.reload());
        log.map(|_| "reloaded").map_err(told)
    };
    let [covered, plain] = [&store, &other].map(File::open);
    let (covered, plain) = (covered.map_err(|_| NO_STORE)?, plain.map_err(|_| NO_STORE)?);
    let through =
        |held: &File| PathBuf::from(format!("/proc/self/fd/{}/watermark", held.as_raw_fd()));
    let sweep = HeldDir::open(&swept).map_err(|_| NO_STORE)?;
    let sweep = HeldLog::in_dir(&sweep).map(|_| "swept");
    Ok(vec![
        format!("a run over the store: {:?}", run_over(&store)),
        format!("a load by the store's path: {:?}", loaded(log_of(&store))),
        format!(
            "a load through a held descriptor: {:?}",
            loaded(through(&covered))
        ),
        format!(
            "a reload through a held descriptor: {:?}",
            reloaded(through(&covered))
        ),
        format!(
            "a load of a log on its directory's mount through a held descriptor: {:?}",
            loaded(through(&plain))
        ),
        format!(
            "the sweep of a staged watermark that holds marks: {:?}",
            sweep.map_err(|error| error.to_string())
        ),
    ])
}

fn log_of(dir: &Path) -> PathBuf {
    dir.join("watermark")
}

type Look = Result<Result<(), String>, i32>;

fn later_looks_at_a_covered_watermark(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let [store, other, swept] = ["store", "other", "swept"].map(|dir| root.join(dir));
    let log = other.join("watermark");
    let landed = Rc::new(std::cell::Cell::new(Ok(())));
    let (lands, source, target) = (Rc::clone(&landed), log.clone(), log_of(&store));
    crate::storage::store::DECODED.set(Some(Box::new(move || {
        lands.set(mount_code(&source, &target, c"", libc::MS_BIND));
    })));
    let reload = FileLog::new(log_of(&store)).and_then(|mut log| log.reload());
    let reload = reload
        .map(|_| "reloaded")
        .map_err(|error| (error.kind(), error.to_string()));
    landed.get()?;
    mount_code(&log, &swept.join("watermark"), c"", libc::MS_BIND)?;
    let cover = fs::metadata(&log).map_err(|_| NO_STORE)?;
    let cover = (cover.dev(), cover.ino());
    let record = [(std::ffi::OsString::from("authority"), cover)];
    let look =
        |dir: &Path, resolved: bool, recorded: &[(std::ffi::OsString, (u64, u64))]| -> Look {
            let held = HeldDir::open(dir).map_err(|_| NO_STORE)?;
            let names = held.names().map_err(|_| NO_STORE)?;
            let file = |name: &String| {
                let entry = fs::symlink_metadata(held.at(name)).map_err(|_| NO_STORE)?;
                Ok((entry.dev(), entry.ino()))
            };
            let listed = names.iter().map(file).collect::<Result<Vec<_>, i32>>()?;
            let store = LocalStore::over(held.clone(), owner()).map_err(|_| NO_STORE)?;
            let stored = (&names[..], &listed[..]);
            Ok(unguarded(
                &store,
                resolved.then_some(cover),
                stored,
                recorded,
            ))
        };
    Ok(vec![
        format!("a reload whose file a mount covers behind its decode: {reload:?}"),
        format!(
            "the reset's look, the covering file under a local record's name: {:?}",
            look(&store, true, &record)?
        ),
        format!(
            "the reset's look, a marked stage beside the covered log: {:?}",
            look(&swept, false, &[])?
        ),
    ])
}

#[test]
fn each_later_look_at_a_covered_watermark_answers_its_placement() {
    run_body(
        "soak::store::tests::record_mount::each_later_look_at_a_covered_watermark_answers_its_placement",
        DEADLINE,
        || {
            let root = logs("watermark-later-looks");
            let seen = rows_of(&root, later_looks_at_a_covered_watermark);
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            let mounted = format!("the file watermark {OTHER_MOUNT}");
            let unplaced = format!(
                "Err(\"soak store: the watermark's file cannot be held to the store directory's mount, and \
                 nothing is removed: {mounted}\")"
            );
            assert_eq!(
                seen,
                [
                    format!(
                        "a reload whose file a mount covers behind its decode: Err((InvalidData, \
                         {mounted:?}))"
                    ),
                    format!(
                        "the reset's look, the covering file under a local record's name: {unplaced}"
                    ),
                    format!("the reset's look, a marked stage beside the covered log: {unplaced}"),
                ],
                "each look behind the first open answers a covered watermark with its placement"
            );
        },
    );
}

/// Another store's watermark decodes and passes the log's owner, mode and link checks, so the mount ID alone
/// distinguishes the bind-mounted watermark from the log it covers. A raise through the covering mount would
/// lift the other store's marks above its shard record, which that store's next run refuses as a regression.
#[test]
fn a_file_mounted_at_the_watermark_s_name_is_refused_ahead_of_every_write() {
    run_body(
        "soak::store::tests::record_mount::a_file_mounted_at_the_watermark_s_name_is_refused_ahead_of_every_write",
        DEADLINE,
        || {
            let root = logs("watermark-mount");
            let kept = [
                root.join("other/watermark"),
                root.join("swept/watermark.tmp"),
            ];
            let swept = fs::canonicalize(root.join("swept")).unwrap();
            let before = kept.each_ref().map(|path| fs::read(path).ok());
            let seen = rows_of(&root, file_at_the_watermark_s_name);
            let after = kept.each_ref().map(|path| fs::read(path).ok());
            let next = run_over(&root.join("other"));
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            let mounted = format!("the file watermark {OTHER_MOUNT}");
            let refused = format!("Err((InvalidData, {mounted:?}))");
            assert_eq!(
                seen,
                [
                    format!(
                        "a run over the store: Err({:?})",
                        format!("soak watermark: {mounted}")
                    ),
                    format!("a load by the store's path: {refused}"),
                    format!("a load through a held descriptor: {refused}"),
                    format!("a reload through a held descriptor: {refused}"),
                    "a load of a log on its directory's mount through a held descriptor: Ok(\"loaded\")"
                        .to_owned(),
                    format!(
                        "the sweep of a staged watermark that holds marks: Err({:?})",
                        format!(
                            "kept the staging entry \"watermark.tmp\" in {}: its read failed: {mounted}",
                            swept.display()
                        )
                    ),
                ],
                "each open of a file mounted at the name of the watermark is refused with the mount named"
            );
            assert!(
                before == after && before.iter().all(Option::is_some),
                "the mounted log and the staged watermark keep their bytes"
            );
            assert_eq!(
                next,
                Ok("opened"),
                "the store whose log was mounted opens its next run"
            );
        },
    );
}
