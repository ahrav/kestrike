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

const NO_MOUNT_ID: &str = "the kernel reports no mount ID for the file";
const REFUSED_MOUNT: &str = "this host refuses a mount in a user and mount namespace";

type Answer = Result<Option<(u64, String)>, (io::ErrorKind, String)>;
type Rows = fn(&Path) -> Result<Vec<String>, i32>;

pub(super) fn other_mount(dir: &Path, name: &str) -> Result<String, i32> {
    let id = |path: &Path| {
        let mut pin = OpenOptions::new();
        let held = pin.read(true).custom_flags(libc::O_PATH).open(path).ok()?;
        let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", held.as_raw_fd())).ok()?;
        let id = info.lines().find_map(|line| line.strip_prefix("mnt_id:"))?;
        id.trim().parse::<u64>().ok()
    };
    let (Some(file), Some(directory)) = (id(&dir.join(name)), id(dir)) else {
        return Err(NO_PLACE);
    };
    Ok(format!(
        "the file {name} stands on another mount (mount ID {file}) than its directory (mount ID \
         {directory})"
    ))
}

fn led<const N: usize>(seen: &[String]) -> (&[String; N], &[String]) {
    let led = seen.split_first_chunk::<N>();
    led.unwrap_or_else(|| {
        panic!("premise: the copy's report leads with {N} placement texts: {seen:?}")
    })
}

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
    let loaded = store.load(&key).map(held).map_err(told);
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
        other_mount(&store, "shard-1")?,
        other_mount(&store, "shard-2")?,
        admitted("a record on the store directory's mount", &mut held, 3),
        refused("another store's record mounted at shard-1", &mut held, 1),
        refused("an empty private file mounted at shard-2", &mut held, 2),
    ];
    drop(held);
    rows.push(format!("a run over the store: {:?}", run_over(&store)));
    Ok(rows)
}

pub(super) fn run_over(dir: &Path) -> Result<&'static str, String> {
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
    let report = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(root.join("report"));
    let rows = match rows(root) {
        Ok(rows) => rows,
        Err(code) => return code,
    };
    let written =
        report.and_then(|mut report| io::Write::write_all(&mut report, rows.join("\n").as_bytes()));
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
            let ([first, second], seen) = led(&seen);
            let mounted = |text: &String| untaken(text.clone());
            assert_eq!(
                seen,
                [
                    format!(
                        "a record on the store directory's mount: {}; slot steps heard: true",
                        taken("c")
                    ),
                    format!(
                        "another store's record mounted at shard-1: {}; slot steps []",
                        mounted(first)
                    ),
                    format!(
                        "an empty private file mounted at shard-2: {}; slot steps []",
                        mounted(second)
                    ),
                    format!("a run over the store: Err(\"soak store: {first}; {UNPLACED}\")"),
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
    let [store, other, swept, unmarked] =
        ["store", "other", "swept", "unmarked"].map(|dir| root.join(dir));
    for dir in [&store, &other, &swept, &unmarked] {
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
    super::staged(&unmarked.join("watermark"), b"");
    super::staged(
        &unmarked.join("watermark.tmp"),
        &Watermark::default().encode().unwrap(),
    );
    root
}

fn file_at_the_watermark_s_name(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let [store, other, swept, unmarked] =
        ["store", "other", "swept", "unmarked"].map(|dir| root.join(dir));
    let log = other.join("watermark");
    mount_code(&log, &store.join("watermark"), c"", libc::MS_BIND)?;
    mount_code(&log, &swept.join("watermark"), c"", libc::MS_BIND)?;
    mount_code(&log, &unmarked.join("watermark"), c"", libc::MS_BIND)?;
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
    let sweep = |dir: &Path| -> Result<Result<&'static str, String>, i32> {
        let held = HeldDir::open(dir).map_err(|_| NO_STORE)?;
        let swept = HeldLog::in_dir(&held).map(|_| "swept");
        Ok(swept.map_err(|error| error.to_string()))
    };
    Ok(vec![
        other_mount(&store, "watermark")?,
        other_mount(&swept, "watermark")?,
        other_mount(&unmarked, "watermark")?,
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
            sweep(&swept)?
        ),
        format!(
            "the sweep of a staged watermark that holds no mark: {:?}",
            sweep(&unmarked)?
        ),
    ])
}

fn log_of(dir: &Path) -> PathBuf {
    dir.join("watermark")
}

fn cause(error: &io::Error) -> &'static str {
    match Misplaced::of(error) {
        Some(Misplaced::OtherMount { .. }) => "OtherMount",
        Some(Misplaced::NoMountId(_)) => "NoMountId",
        Some(Misplaced::Unread(..)) => "Unread",
        None => "untyped",
    }
}

fn covered(held: i32, directory: &Path, rest: &Path) -> Result<(), i32> {
    let descriptors = Path::new("/proc/thread-self/fd");
    mount_code(Path::new("none"), descriptors, c"tmpfs", 0)?;
    for descriptor in 0..256 {
        let target = match descriptor == held {
            true => directory,
            false => rest,
        };
        std::os::unix::fs::symlink(target, descriptors.join(descriptor.to_string()))
            .map_err(|_| NO_REPORT)?;
    }
    Ok(())
}

fn records_under_covered_descriptors(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let other = root.join("other");
    let mut held = over(&root.join("store"))?;
    covered(held.dir.0.as_raw_fd(), &other, &other.join("shard-1"))?;
    let loaded = held.load(&key(1));
    let fresh = held.write(&key(9), &Write::Create(b"new".to_vec()));
    let links = fs::metadata(other.join("shard-1"))
        .map(|meta| meta.nlink())
        .map_err(|_| NO_STORE)?;
    let names = super::names(&root.join("store"));
    Ok(vec![
        format!(
            "the load's cause: {:?}",
            loaded.map(|_| "loaded").map_err(|error| cause(&error))
        ),
        refused("a record under the cover", &mut held, 1),
        format!("a create under the cover of a record the store does not hold: {fresh:?}"),
        format!("the link count of the other store's record behind the create: {links}"),
        format!("the held store's names behind the create: {names:?}"),
    ])
}

fn open_under_covered_descriptors(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let (store, other) = (root.join("store"), root.join("other"));
    covered(-1, &other, &other)?;
    let opened = HeldDir::open(&store).map(|_| "opened");
    let run = run_over(&store).map_err(|line| line.contains("reached another directory"));
    Ok(vec![
        format!(
            "the store directory's open: {:?}",
            opened.map_err(|error| cause(&error))
        ),
        format!("a run over the store: {run:?}"),
    ])
}

fn entries(dir: &Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .map(|name| (name.clone(), fs::read(dir.join(name)).unwrap()))
        .collect();
    entries.sort();
    entries
}

#[test]
fn a_store_under_a_covered_descriptor_directory_reads_and_writes_its_own_records_or_refuses() {
    run_body(
        "soak::store::tests::record_mount::a_store_under_a_covered_descriptor_directory_reads_and_writes_its_own_records_or_refuses",
        DEADLINE,
        || {
            let root = stores("record-held-directory");
            let before = entries(&root.join("other"));
            let seen = rows_of(&root, records_under_covered_descriptors);
            let after = entries(&root.join("other"));
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            let reached = "the mount of the file shard-1 or of its directory could not be read: the reopen \
                           through /proc/thread-self/fd reached another file than the pinned entry";
            assert_eq!(
                seen,
                [
                    "the load's cause: Err(\"Unread\")".to_owned(),
                    format!(
                        "a record under the cover: {}; slot steps []",
                        untaken(reached.to_owned())
                    ),
                    "a create under the cover of a record the store does not hold: Unknown"
                        .to_owned(),
                    "the link count of the other store's record behind the create: 1".to_owned(),
                    "the held store's names behind the create: [\"shard-1\", \"shard-2\", \"shard-3\"]"
                        .to_owned(),
                ],
                "a store reads and writes the record of its held directory or refuses under a cover of \
                 the descriptor directory"
            );
            assert!(
                before == after,
                "the other store keeps its entries and gains none: {after:?}"
            );
        },
    );
}

#[test]
fn a_store_directory_s_open_under_a_covered_descriptor_directory_is_refused() {
    run_body(
        "soak::store::tests::record_mount::a_store_directory_s_open_under_a_covered_descriptor_directory_is_refused",
        DEADLINE,
        || {
            let root = logs("open-descriptor-cover");
            let before = entries(&root.join("other"));
            let seen = rows_of(&root, open_under_covered_descriptors);
            let after = entries(&root.join("other"));
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            assert_eq!(
                seen,
                [
                    "the store directory's open: Err(\"Unread\")",
                    "a run over the store: Err(true)",
                ],
                "the open of a store directory whose descriptor path reaches another directory"
            );
            assert!(before == after, "the other store keeps its entries");
        },
    );
}

/// What a soak's open of its directories tells where the descriptor directory is covered behind `step`: whether the
/// refusal states the state directory's rule, whether it names the cause, and whether it ends in the act.
fn told_behind(root: &Path, step: Admission) -> Result<String, i32> {
    let lock = super::locked_under(root)?;
    let landed = Rc::new(std::cell::Cell::new(Err(NO_REPORT)));
    let lands = Rc::clone(&landed);
    BEHIND.set(Some((
        step,
        Box::new(move || {
            let beside = Path::new("/beside");
            lands.set(covered(-1, beside, beside));
        }),
    )));
    let told = store_dir(&lock).map(|_| "opened").map_err(|line| {
        (
            line.starts_with("soak store: the state directory must be "),
            line.contains("the path reached another directory than the held one"),
            line.ends_with(UNPLACED),
        )
    });
    drop(BEHIND.take());
    landed.get()?;
    Ok(format!("{told:?}"))
}

fn store_under_covered_descriptors(root: &Path) -> Result<Vec<String>, i32> {
    let told = told_behind(root, Admission::Made)?;
    Ok(vec![format!("the store directory: {told}")])
}

/// The rule's check reads the kernel's overflow user ID through the descriptor directory, so the cover goes on
/// behind that check.
fn state_under_covered_descriptors(root: &Path) -> Result<Vec<String>, i32> {
    let told = told_behind(root, Admission::Rule)?;
    Ok(vec![format!("the state directory: {told}")])
}

#[test]
fn a_soak_whose_directory_is_opened_under_a_covered_descriptor_directory_is_told_to_escalate() {
    run_body(
        "soak::store::tests::record_mount::a_soak_whose_directory_is_opened_under_a_covered_descriptor_directory_is_told_to_escalate",
        DEADLINE,
        || {
            let covers: [(&str, Rows); 2] = [
                ("store-open-cover", store_under_covered_descriptors),
                ("state-open-cover", state_under_covered_descriptors),
            ];
            let mut seen = Vec::new();
            for (name, rows) in covers {
                let root = super::mount_root(name);
                DirBuilder::new()
                    .mode(0o700)
                    .create(root.join("beside").join(STORE_DIR))
                    .unwrap();
                let told = rows_of(&root, rows);
                fs::remove_dir_all(&root).unwrap();
                let Some(told) = told else {
                    return not_run(REFUSED_MOUNT);
                };
                seen.extend(told);
            }
            assert_eq!(
                seen,
                [
                    "the store directory: Err((false, true, true))",
                    "the state directory: Err((true, true, true))",
                ],
                "each refusal: (it states the state directory's rule, it names the cause, it ends in the act)"
            );
        },
    );
}

/// Covers the descriptor directory so that the lock's descriptor leads to `/beside` and every other one to the store
/// directory there, which passes each check of a store directory.
fn covered_by_another_store(lock: &OwnerLock) -> Result<(), i32> {
    let anchored = lock.directory().anchored();
    let own = (anchored.file_name().and_then(|name| name.to_str()))
        .and_then(|name| name.parse().ok())
        .ok_or(NO_REPORT)?;
    let beside = Path::new("/beside");
    covered(own, beside, &beside.join(STORE_DIR))
}

fn told_of(dir: io::Result<Option<(u64, u64)>>) -> &'static str {
    let at = |path: &str| {
        let meta = fs::symlink_metadata(Path::new(path).join(STORE_DIR)).ok();
        meta.map(|meta| (meta.dev(), meta.ino()))
    };
    match dir {
        Err(_) => "refused",
        Ok(None) => "absent",
        Ok(dir) if dir == at("/state") => "the lock's own store directory",
        Ok(dir) if dir == at("/beside") => "the other directory's store directory",
        Ok(Some(_)) => "neither",
    }
}

fn first_open_under_another_store(root: &Path) -> Result<Vec<String>, i32> {
    let lock = super::locked_under(root)?;
    for parent in ["/state", "/beside"] {
        let made = DirBuilder::new()
            .mode(0o700)
            .create(Path::new(parent).join(STORE_DIR));
        made.map_err(|_| NO_STORE)?;
    }
    covered_by_another_store(&lock)?;
    let held = Hold::take(&lock).metadata();
    let held = held.map(|meta| meta.map(|meta| (meta.dev(), meta.ino())));
    Ok(vec![format!("the first open: {}", told_of(held))])
}

fn create_under_another_store(root: &Path) -> Result<Vec<String>, i32> {
    let lock = Rc::new(super::locked_under(root)?);
    (DirBuilder::new()
        .mode(0o700)
        .create(Path::new("/beside").join(STORE_DIR)))
    .map_err(|_| NO_STORE)?;
    let landed = Rc::new(std::cell::Cell::new(Err(NO_REPORT)));
    let (lands, own) = (Rc::clone(&landed), Rc::clone(&lock));
    BEHIND.set(Some((
        Admission::State,
        Box::new(move || lands.set(covered_by_another_store(&own))),
    )));
    let dir = store_dir(&lock).map_err(io::Error::other);
    drop(BEHIND.take());
    landed.get()?;
    let dir = dir.and_then(|(dir, _)| dir.0.metadata());
    let dir = dir.map(|meta| Some((meta.dev(), meta.ino())));
    let made = ["/state", "/beside"].map(|dir| Path::new(dir).join(STORE_DIR).exists());
    Ok(vec![
        format!("the create and its open: {}", told_of(dir)),
        format!("a store directory stands in (the lock's, the other) directory: {made:?}"),
    ])
}

#[test]
fn a_store_directory_is_opened_and_made_in_the_lock_s_directory_under_a_cover_that_leads_to_another()
 {
    run_body(
        "soak::store::tests::record_mount::a_store_directory_is_opened_and_made_in_the_lock_s_directory_under_a_cover_that_leads_to_another",
        DEADLINE,
        || {
            let covers: [(&str, Rows); 2] = [
                ("store-first-open", first_open_under_another_store),
                ("store-create", create_under_another_store),
            ];
            let mut seen = Vec::new();
            for (name, rows) in covers {
                let root = super::mount_root(name);
                let told = rows_of(&root, rows);
                fs::remove_dir_all(&root).unwrap();
                let Some(told) = told else {
                    return not_run(REFUSED_MOUNT);
                };
                seen.extend(told);
            }
            assert_eq!(
                seen,
                [
                    "the first open: refused",
                    "the create and its open: refused",
                    "a store directory stands in (the lock's, the other) directory: [true, true]",
                ],
                "a cover whose entries lead to a store directory of another parent"
            );
        },
    );
}

/// A reset over a run's store with a file mounted at `covered` in the lock's directory, and the entries that go.
fn reset_under_a_mount(root: &Path, covered: &str) -> Result<Vec<String>, i32> {
    let mut lock = super::locked_under(root)?;
    let state = Path::new("/state");
    volume_open(&mut lock, "vol-0a", Reach::Shared).map_err(|_| NO_STORE)?;
    super::staged(&state.join("authority"), b"a local record");
    let source = Path::new("/beside/source");
    super::staged(source, b"another file");
    mount_code(source, &state.join(covered), c"", libc::MS_BIND)?;
    let place = state.join(covered);
    let name = place.file_name().and_then(std::ffi::OsStr::to_str);
    let (Some(directory), Some(name)) = (place.parent(), name) else {
        return Err(NO_PLACE);
    };
    let mounted = other_mount(directory, name)?;
    let names = || [super::names(&state.join(STORE_DIR)), super::names(state)].concat();
    let before = names();
    let told = emptied(&mut lock, &[]).map_err(|line| line.contains(&mounted));
    let after = names();
    let gone: Vec<_> = before.iter().filter(|name| !after.contains(name)).collect();
    Ok(vec![format!("{covered}: {told:?}, removed {gone:?}")])
}

#[test]
fn a_reset_over_a_store_with_its_shard_record_refuses_a_mounted_entry_ahead_of_its_first_removal() {
    run_body(
        "soak::store::tests::record_mount::a_reset_over_a_store_with_its_shard_record_refuses_a_mounted_entry_ahead_of_its_first_removal",
        DEADLINE,
        || {
            let covers: [(&str, Rows); 2] = [
                ("reset-mounted-page", |root| {
                    reset_under_a_mount(root, "soak-store/page-1-0")
                }),
                ("reset-mounted-authority", |root| {
                    reset_under_a_mount(root, "authority")
                }),
            ];
            let mut seen = Vec::new();
            for (name, rows) in covers {
                let root = super::mount_root(name);
                let told = rows_of(&root, rows);
                fs::remove_dir_all(&root).unwrap();
                let Some(told) = told else {
                    return not_run(REFUSED_MOUNT);
                };
                seen.extend(told);
            }
            assert_eq!(
                seen,
                [
                    "soak-store/page-1-0: Err(true), removed []",
                    "authority: Err(true), removed []",
                ],
                "a mount point takes no unlink: (whether the refusal names the mount; the entries the reset removed)"
            );
        },
    );
}

fn log_under_covered_descriptors(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let [store, other] = ["store", "other"].map(|dir| root.join(dir));
    let marks = |dir: &Path| FileLog::new(log_of(dir)).and_then(|log| log.load());
    let (own, decoy) = (marks(&store), marks(&other));
    let (own, decoy) = (own.map_err(|_| NO_STORE)?, decoy.map_err(|_| NO_STORE)?);
    let held = HeldDir::open(&store).map_err(|_| NO_STORE)?;
    let mut log = HeldLog::in_dir(&held).map_err(|_| NO_STORE)?;
    log.reload().map_err(|_| NO_STORE)?;
    covered(held.0.as_raw_fd(), &other, &log_of(&other))?;
    let told = |read: io::Result<Watermark>| match read {
        Ok(mark) if mark == own => Ok("the held directory's marks"),
        Ok(mark) if mark == decoy => Ok("the decoy's marks"),
        Ok(_) => Ok("other marks"),
        Err(error) => Err((cause(&error), error.to_string())),
    };
    let shard = Shard::new(SHARD).unwrap();
    let raised = log.raise(&own, &[Key::Shard(shard)]);
    Ok(vec![
        format!(
            "premise: the stores' marks differ and the held one marks its shard: {:?}",
            (own != decoy, own.shard_mark(shard).is_some())
        ),
        format!(
            "a raise under the cover: {:?}",
            raised.map_err(|error| error.kind())
        ),
        format!("a load under the cover: {:?}", told(log.load())),
        format!("a reload under the cover: {:?}", told(log.reload())),
    ])
}

#[test]
fn a_log_under_a_covered_descriptor_directory_reads_its_held_directory_s_file_or_refuses() {
    run_body(
        "soak::store::tests::record_mount::a_log_under_a_covered_descriptor_directory_reads_its_held_directory_s_file_or_refuses",
        DEADLINE,
        || {
            let root = logs("watermark-descriptor-cover");
            let decoy = fs::read(root.join("other/watermark")).unwrap();
            let seen = rows_of(&root, log_under_covered_descriptors);
            let kept = fs::read(root.join("other/watermark")).unwrap();
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            let reached = "the mount of the file watermark or of its directory could not be read: the reopen \
                           through /proc/thread-self/fd reached another file than the pinned entry";
            assert_eq!(
                seen,
                [
                    "premise: the stores' marks differ and the held one marks its shard: (true, true)"
                        .to_owned(),
                    "a raise under the cover: Ok(())".to_owned(),
                    format!("a load under the cover: Err((\"Unread\", {reached:?}))"),
                    format!("a reload under the cover: Err((\"Unread\", {reached:?}))"),
                ],
                "a log of a held directory reads that directory's file or refuses under a cover of the \
                 descriptor directory"
            );
            assert!(decoy == kept, "the decoy keeps its bytes");
        },
    );
}

fn log_bound_over_its_replaced_name(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let [store, other] = ["store", "other"].map(|dir| root.join(dir));
    let held = HeldDir::open(&store).map_err(|_| NO_STORE)?;
    let mut log = HeldLog::in_dir(&held).map_err(|_| NO_STORE)?;
    let own = log.reload().map_err(|_| NO_STORE)?;
    let aside = root.join("aside");
    fs::rename(log_of(&store), &aside).map_err(|_| NO_STORE)?;
    fs::copy(log_of(&other), log_of(&store)).map_err(|_| NO_STORE)?;
    mount_code(&aside, &log_of(&store), c"", libc::MS_BIND)?;
    let file = |path: &Path| fs::metadata(path).map(|file| (file.dev(), file.ino()));
    let bound =
        file(&log_of(&store)).map_err(|_| NO_STORE)? == file(&aside).map_err(|_| NO_STORE)?;
    let raised = log.raise(&own, &[Key::Shard(Shard::new(SHARD).unwrap())]);
    Ok(vec![
        format!("premise: the log's name resolves to the file the log holds open: {bound}"),
        format!(
            "a raise into the log bound over its replaced name: {:?}",
            raised.map_err(|error| cause(&error))
        ),
    ])
}

/// A look by device and inode passes the log's open file when a mount binds that file over its own name.
/// Unmounting the bind exposes the replacement at the log's name. A raise written through the bind would remain
/// in `aside`.
#[test]
fn a_raise_into_a_log_bound_over_its_replaced_name_is_refused() {
    run_body(
        "soak::store::tests::record_mount::a_raise_into_a_log_bound_over_its_replaced_name_is_refused",
        DEADLINE,
        || {
            let root = logs("watermark-bound-over-name");
            let seen = rows_of(&root, log_bound_over_its_replaced_name);
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            assert_eq!(
                seen,
                [
                    "premise: the log's name resolves to the file the log holds open: true",
                    "a raise into the log bound over its replaced name: Err(\"OtherMount\")",
                ],
                "a raise's look at the log's name compares the mount as the open does"
            );
        },
    );
}

fn stage_swept_under_a_mount_behind_the_log_s_open(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let [store, other] = ["store", "other"].map(|dir| root.join(dir));
    let marks = fs::read(log_of(&other)).map_err(|_| NO_STORE)?;
    let stage = store.join("watermark.tmp");
    super::staged(&stage, &marks);
    let landed = Rc::new(std::cell::Cell::new(Ok(())));
    let (lands, source, target) = (Rc::clone(&landed), log_of(&other), log_of(&store));
    crate::storage::store::DECODED.set(Some(Box::new(move || {
        lands.set(mount_code(&source, &target, c"", libc::MS_BIND));
    })));
    let held = HeldDir::open(&store).map_err(|_| NO_STORE)?;
    let swept = HeldLog::in_dir(&held).map(|_| "swept");
    let ran = crate::storage::store::DECODED.take().is_none();
    landed.get()?;
    Ok(vec![
        other_mount(&store, "watermark")?,
        format!("premise: the mount landed at the sweep's write-back: {ran}"),
        format!(
            "the sweep of a marked stage whose log a mount covers behind its open: {:?}",
            swept.map_err(|error| error.to_string())
        ),
        format!("the stage stands: {}", stage.exists()),
    ])
}

#[test]
fn a_marked_stage_stands_where_a_mount_covers_its_log_behind_the_sweep_s_write_back() {
    run_body(
        "soak::store::tests::record_mount::a_marked_stage_stands_where_a_mount_covers_its_log_behind_the_sweep_s_write_back",
        DEADLINE,
        || {
            let root = logs("watermark-sweep-cover");
            let store = fs::canonicalize(root.join("store")).unwrap();
            let seen = rows_of(&root, stage_swept_under_a_mount_behind_the_log_s_open);
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            let ([mounted], seen) = led(&seen);
            assert_eq!(
                seen,
                [
                    "premise: the mount landed at the sweep's write-back: true".to_owned(),
                    format!(
                        "the sweep of a marked stage whose log a mount covers behind its open: Err({:?})",
                        format!(
                            "kept the staging entry \"watermark.tmp\" in {}: its read failed: {mounted}; \
                             {UNPLACED}",
                            store.display()
                        )
                    ),
                    "the stage stands: true".to_owned(),
                ],
                "the sweep reads the log's name again behind its write-back and keeps the stage"
            );
        },
    );
}

fn stage_swept_through_a_second_view_of_the_directory(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let [store, other, view] = ["store", "other", "view"].map(|dir| root.join(dir));
    DirBuilder::new()
        .mode(0o700)
        .create(&view)
        .map_err(|_| NO_STORE)?;
    mount_code(&store, &view, c"", libc::MS_BIND)?;
    let marks = fs::read(log_of(&other)).map_err(|_| NO_STORE)?;
    let stage = store.join("watermark.tmp");
    super::staged(&stage, &marks);
    let built = HeldDir::open(&store).map_err(|_| NO_STORE)?;
    let swept = HeldDir::open(&view).map_err(|_| NO_STORE)?;
    let log = FileLog::in_dir(built.0.as_fd(), "watermark").map_err(|_| NO_STORE)?;
    let landed = Rc::new(std::cell::Cell::new(Ok(())));
    let (lands, source, target) = (Rc::clone(&landed), log_of(&other), log_of(&view));
    crate::storage::store::DECODED.set(Some(Box::new(move || {
        lands.set(mount_code(&source, &target, c"", libc::MS_BIND));
    })));
    let kept = log.swept(swept.0.as_fd()).1;
    let ran = crate::storage::store::DECODED.take().is_none();
    landed.get()?;
    let covered = |dir: &Path| {
        let log = File::open(log_of(dir)).and_then(|log| Place::of(&log));
        Ok::<_, i32>(mount_of(dir)? != log.map_err(|_| NO_PLACE)?.mount)
    };
    Ok(vec![
        format!(
            "premise: the mount landed at the write-back, over the swept view's log alone: {:?}",
            (ran, covered(&view)?, covered(&store)?)
        ),
        format!(
            "the sweep's kept entries, each with whether its cause is a placement: {:?}",
            kept.iter().map(|kept| kept.misplaced()).collect::<Vec<_>>()
        ),
        format!("the stage stands: {}", stage.exists()),
    ])
}

#[test]
fn a_sweep_through_a_second_view_of_the_directory_looks_the_log_up_on_the_view_it_sweeps() {
    run_body(
        "soak::store::tests::record_mount::a_sweep_through_a_second_view_of_the_directory_looks_the_log_up_on_the_view_it_sweeps",
        DEADLINE,
        || {
            let root = logs("watermark-sweep-view");
            let seen = rows_of(&root, stage_swept_through_a_second_view_of_the_directory);
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            assert_eq!(
                seen,
                [
                    "premise: the mount landed at the write-back, over the swept view's log alone: \
                     (true, true, false)",
                    "the sweep's kept entries, each with whether its cause is a placement: [true]",
                    "the stage stands: true",
                ],
                "the look behind the write-back reads the log's name on the directory view the sweep was \
                 given"
            );
        },
    );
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
    fs::hard_link(log_of(&store), store.join("second")).map_err(|_| NO_STORE)?;
    let reload = FileLog::new(log_of(&store)).and_then(|mut log| log.reload());
    let reload = reload
        .map(|_| "reloaded")
        .map_err(|error| (cause(&error), error.to_string()));
    landed.get()?;
    let shard = Shard::new(SHARD).unwrap();
    let covers = [
        (
            root.join("staged"),
            format!("{}.tmp", name_of(&Key::Shard(shard))),
        ),
        (root.join("paged"), name_of(&Key::Page(shard, 0))),
    ];
    for (dir, name) in &covers {
        DirBuilder::new()
            .mode(0o700)
            .create(dir)
            .map_err(|_| NO_STORE)?;
        super::staged(&dir.join(name), b"");
        let source = other.join(name_of(&Key::Shard(shard)));
        mount_code(&source, &dir.join(name), c"", libc::MS_BIND)?;
    }
    mount_code(&log, &swept.join("watermark"), c"", libc::MS_BIND)?;
    let blank = root.join("blank");
    DirBuilder::new()
        .mode(0o700)
        .create(&blank)
        .map_err(|_| NO_STORE)?;
    super::staged(
        &log_of(&blank),
        &Watermark::default().encode().map_err(|_| NO_STORE)?,
    );
    super::staged(&blank.join("watermark.tmp"), b"");
    super::staged(&root.join("empty"), b"");
    let stage = blank.join("watermark.tmp");
    mount_code(&root.join("empty"), &stage, c"", libc::MS_BIND)?;
    let cover = fs::metadata(&log).map_err(|_| NO_STORE)?;
    let cover = (cover.dev(), cover.ino());
    let record = [(std::ffi::OsString::from("authority"), cover)];
    let look =
        |dir: &Path, resolved: bool, recorded: &[(std::ffi::OsString, (u64, u64))]| -> Look {
            let held = HeldDir::open(dir).map_err(|_| NO_STORE)?;
            let names = held.names().map_err(|_| NO_STORE)?;
            let file = |name: &std::ffi::OsString| {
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
                "nothing is removed",
            ))
        };
    Ok(vec![
        other_mount(&store, "watermark")?,
        other_mount(&swept, "watermark")?,
        other_mount(&covers[0].0, "shard-1.tmp")?,
        other_mount(&covers[1].0, "page-1-0")?,
        other_mount(&blank, "watermark.tmp")?,
        format!("a reload whose file a mount covers behind its decode: {reload:?}"),
        format!(
            "the reset's look, the covering file under a local record's name: {:?}",
            look(&store, true, &record)?
        ),
        format!(
            "the reset's look, a marked stage beside the covered log: {:?}",
            look(&swept, false, &[])?
        ),
        format!(
            "the reset's look, a covered stage of the shard record: {:?}",
            look(&covers[0].0, false, &[])?
        ),
        format!(
            "the reset's look, a covered first coverage page: {:?}",
            look(&covers[1].0, false, &[])?
        ),
        format!(
            "the reset's look, an empty file bound at the watermark's staging name: {:?}",
            look(&blank, true, &[])?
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
            let ([mounted, swept, staged, paged, blank], seen) = led(&seen);
            let unplaced = |mounted: &String| {
                format!(
                    "Err(\"soak store: the watermark's file cannot be held to the store directory's mount, \
                     and nothing is removed: {mounted}; {UNPLACED}\")"
                )
            };
            let unheld = |mounted: &String| {
                format!(
                    "Err(\"soak store: an entry of the store directory cannot be held to the directory's \
                     mount, and nothing is removed: {mounted}; {UNPLACED}\")"
                )
            };
            assert_eq!(
                seen,
                [
                    format!(
                        "a reload whose file a mount covers behind its decode: Err((\"OtherMount\", \
                         {mounted:?}))"
                    ),
                    format!(
                        "the reset's look, the covering file under a local record's name: {}",
                        unplaced(mounted)
                    ),
                    format!(
                        "the reset's look, a marked stage beside the covered log: {}",
                        unplaced(swept)
                    ),
                    format!(
                        "the reset's look, a covered stage of the shard record: {}",
                        unheld(staged)
                    ),
                    format!(
                        "the reset's look, a covered first coverage page: {}",
                        unheld(paged)
                    ),
                    format!(
                        "the reset's look, an empty file bound at the watermark's staging name: {}",
                        unheld(blank)
                    ),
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
                root.join("unmarked/watermark.tmp"),
            ];
            let [swept, unmarked] =
                ["swept", "unmarked"].map(|dir| fs::canonicalize(root.join(dir)).unwrap());
            let before = kept.each_ref().map(|path| fs::read(path).ok());
            for path in &kept {
                let file = OpenOptions::new().write(true).open(path).unwrap();
                file.set_modified(staged_at()).unwrap();
            }
            let seen = rows_of(&root, file_at_the_watermark_s_name);
            let after = kept.each_ref().map(|path| fs::read(path).ok());
            let written = kept
                .each_ref()
                .map(|path| fs::metadata(path).and_then(|file| file.modified()).ok());
            let next = run_over(&root.join("other"));
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            let ([mounted, in_swept, in_unmarked], seen) = led(&seen);
            let refused = format!("Err((InvalidData, {mounted:?}))");
            assert_eq!(
                seen,
                [
                    format!(
                        "a run over the store: Err({:?})",
                        format!("soak watermark: {mounted}; {UNPLACED}")
                    ),
                    format!("a load by the store's path: {refused}"),
                    format!("a load through a held descriptor: {refused}"),
                    format!("a reload through a held descriptor: {refused}"),
                    "a load of a log on its directory's mount through a held descriptor: Ok(\"loaded\")"
                        .to_owned(),
                    format!(
                        "the sweep of a staged watermark that holds marks: Err({:?})",
                        format!(
                            "kept the staging entry \"watermark.tmp\" in {}: its read failed: {in_swept}; {UNPLACED}",
                            swept.display()
                        )
                    ),
                    format!(
                        "the sweep of a staged watermark that holds no mark: Err({:?})",
                        format!(
                            "kept the staging entry \"watermark.tmp\" in {}: its read failed: {in_unmarked}; {UNPLACED}",
                            unmarked.display()
                        )
                    ),
                ],
                "each open of a file mounted at the name of the watermark is refused with the mount named"
            );
            assert!(
                before == after && before.iter().all(Option::is_some),
                "the mounted log and the two staged watermarks keep their bytes"
            );
            assert_eq!(
                written,
                [Some(staged_at()); 3],
                "the mounted log and the two staged watermarks keep the modification time set ahead of \
                 the opens, which a write of equal bytes moves"
            );
            assert_eq!(
                next,
                Ok("opened"),
                "the store whose log was mounted opens its next run"
            );
        },
    );
}

fn staged_at() -> std::time::SystemTime {
    std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

fn file_at_the_watermark_s_staging_name(root: &Path) -> Result<Vec<String>, i32> {
    use crate::bind::record_step::{RecordStep, scripted_run};
    let mut lock = super::locked_under(root)?;
    let store = Path::new("/state").join(STORE_DIR);
    let log = store.join("watermark");
    mount_code(
        Path::new("/beside/watermark"),
        &store.join("watermark.tmp"),
        c"",
        libc::MS_BIND,
    )?;
    let written = |log: &Path| fs::metadata(log).and_then(|log| log.modified()).ok();
    let (opened, reached) = scripted_run(
        &[],
        |_| {},
        || volume_session(&mut lock, "vol-0a").map(|_| "opened"),
    );
    let changes = |(step, _): &&(RecordStep, _)| {
        matches!(
            step,
            RecordStep::Write | RecordStep::FileSync | RecordStep::Unlink
        )
    };
    let changes = reached.iter().filter(changes).count();
    let unwritten = written(&log) == Some(staged_at());
    let stood = super::names(&store);
    let reset = emptied(&mut lock, &[]);
    let stands = super::names(&store) == stood;
    Ok(vec![
        other_mount(&store, "watermark.tmp")?,
        format!(
            "an open: {opened:?}; write, sync and unlink steps reached: {changes}; the log keeps its \
             modification time: {unwritten}"
        ),
        format!("a reset: {reset:?}; every entry of the store directory stands: {stands}"),
    ])
}

fn file_at_a_local_record_s_name(root: &Path) -> Result<Vec<String>, i32> {
    use crate::bind::record_step::{RecordStep, scripted_run};
    let mut lock = super::locked_under(root)?;
    let state = Path::new("/state");
    let store = state.join(STORE_DIR);
    mount_code(
        Path::new("/beside/authority"),
        &state.join("authority"),
        c"",
        libc::MS_BIND,
    )?;
    let stood = [super::names(&store), super::names(state)];
    let (reset, reached) = scripted_run(&[], |_| {}, || emptied(&mut lock, &[]));
    let removals = (reached.iter())
        .filter(|(step, _)| *step == RecordStep::Unlink)
        .count();
    let stands = [super::names(&store), super::names(state)] == stood;
    Ok(vec![
        other_mount(state, "authority")?,
        format!(
            "a reset over a full store: {reset:?}; unlink steps reached: {removals}; every entry of the \
             store and the state directory stands: {stands}"
        ),
    ])
}

/// The bind mount exposes a copy of the store's own `watermark` at `watermark.tmp`. The open's sweep rejects
/// `watermark.tmp` on mount identity before any write, file sync, or unlink. The reset rejects the same entry
/// and preserves every name in the store directory.
#[test]
fn a_file_mounted_at_the_watermark_s_staging_name_is_refused_ahead_of_every_write_and_removal() {
    run_body(
        "soak::store::tests::record_mount::a_file_mounted_at_the_watermark_s_staging_name_is_refused_ahead_of_every_write_and_removal",
        DEADLINE,
        || {
            let root = super::mount_root("stage-mount");
            let state = root.join("state");
            let mut lock = super::lock(&state);
            volume_session(&mut lock, "vol-0a").unwrap();
            drop(lock);
            let store = state.join(STORE_DIR);
            let mounted = root.join("beside/watermark");
            fs::copy(store.join("watermark"), &mounted).unwrap();
            super::staged(&store.join("watermark.tmp"), b"");
            let log = OpenOptions::new()
                .write(true)
                .open(store.join("watermark"))
                .unwrap();
            log.set_modified(staged_at()).unwrap();
            drop(log);
            let kept = [
                mounted,
                store.join("watermark.tmp"),
                store.join("watermark"),
            ];
            let before = kept.each_ref().map(|path| fs::read(path).ok());
            let seen = rows_of(&root, file_at_the_watermark_s_staging_name);
            let after = kept.each_ref().map(|path| fs::read(path).ok());
            fs::remove_dir_all(&root).unwrap();
            let records = super::mount_root("local-record-mount");
            let state = records.join("state");
            let mut lock = super::lock(&state);
            volume_session(&mut lock, "vol-0a").unwrap();
            drop(lock);
            fs::write(state.join("authority"), b"a local record").unwrap();
            fs::write(records.join("beside/authority"), b"a mounted file").unwrap();
            let recorded = rows_of(&records, file_at_a_local_record_s_name);
            fs::remove_dir_all(&records).unwrap();
            let (Some(seen), Some(recorded)) = (seen, recorded) else {
                return not_run(REFUSED_MOUNT);
            };
            let (([cause], seen), ([authority], recorded)) = (led(&seen), led(&recorded));
            let open = format!(
                "soak watermark: kept the staging entry \"watermark.tmp\" in /state/soak-store: its open failed: \
                 {cause}; {UNPLACED}"
            );
            let reset = format!(
                "soak store: the entry \"watermark.tmp\" cannot be held to the store directory's mount, and \
                 nothing is removed: {cause}; {UNPLACED}"
            );
            assert_eq!(
                seen,
                [
                    format!(
                        "an open: Err({open:?}); write, sync and unlink steps reached: 0; the log keeps its \
                         modification time: true"
                    ),
                    format!(
                        "a reset: Err({reset:?}); every entry of the store directory stands: true"
                    ),
                ],
                "the open and the reset each refuse the mounted file with its placement and change nothing"
            );
            assert!(
                before == after && before.iter().all(Option::is_some),
                "the mounted file, the entry beneath the mount and the log keep their bytes"
            );
            let record = format!(
                "local records: the entry \"authority\" cannot be held to the state directory's mount, and \
                 nothing is removed: {authority}; {UNPLACED}"
            );
            assert_eq!(
                recorded,
                [format!(
                    "a reset over a full store: Err({record:?}); unlink steps reached: 0; every entry of the \
                     store and the state directory stands: true"
                )],
                "a reset refuses a file mounted at a local record's name ahead of its first removal"
            );
        },
    );
}

fn file_at_the_label_s_name(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let (store, other) = (root.join("store"), root.join("other"));
    mount_code(
        &other.join("label"),
        &store.join("label"),
        c"",
        libc::MS_BIND,
    )?;
    let dir = HeldDir::open(&store).map_err(|_| NO_STORE)?;
    let told = |error: io::Error| error.to_string();
    let read = VolumeLabel::read(&dir, owner()).map_err(told);
    let mut label = VolumeLabel {
        dir: dir.clone(),
        owner: owner(),
        kept: StoreLabel::Unrecorded,
    };
    let wrote = label.write(StoreLabel::Nothing).map_err(told);
    let mut names = dir.names().map_err(|_| NO_STORE)?;
    names.sort();
    Ok(vec![
        other_mount(&store, "label")?,
        format!("read: {read:?}"),
        format!("write: {wrote:?}"),
        format!("entries: {names:?}"),
    ])
}

#[test]
fn a_file_mounted_at_the_label_s_name_is_refused_ahead_of_every_change() {
    run_body(
        "soak::store::tests::record_mount::a_file_mounted_at_the_label_s_name_is_refused_ahead_of_every_change",
        DEADLINE,
        || {
            let root = stores("label-mount");
            let labels = ["store", "other"].map(|dir| root.join(dir).join("label"));
            let texts = [
                StoreLabel::Nothing,
                StoreLabel::Committed(FormatId([0x22; 16])),
            ];
            for (label, kept) in labels.iter().zip(texts) {
                Mappings::write_private(label, label_text(kept).unwrap().as_bytes()).unwrap();
            }
            let before = labels.each_ref().map(|label| fs::read(label).unwrap());
            let seen = rows_of(&root, file_at_the_label_s_name);
            let after = labels.each_ref().map(|label| fs::read(label).unwrap());
            fs::remove_dir_all(&root).unwrap();
            let Some(seen) = seen else {
                return not_run(REFUSED_MOUNT);
            };
            let ([mounted], seen) = led(&seen);
            let refused = format!("Err({mounted:?})");
            assert_eq!(
                seen,
                [
                    format!("read: {refused}"),
                    format!("write: {refused}"),
                    "entries: [\"label\", \"shard-1\", \"shard-2\", \"shard-3\"]".to_owned(),
                ]
            );
            assert!(before == after, "each label record keeps its bytes");
        },
    );
}
