//! The tests run `authority_directory` and `OwnerLock::check_authority_directory` on real mounts.
//!
//! Each case forks a copy that enters a new user namespace and a new mount namespace. The copy has
//! `CAP_SYS_ADMIN` in its new user namespace, which lets it mount in the associated mount namespace. The copy
//! mounts a `tmpfs` at `/run` and at `/var/run` of a scratch root and enters that root by `chroot`.

use std::ffi::{CStr, CString};
use std::fs;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::authority::{FreshRecords, RAMFS_MAGIC, authority_directory, refusal_name};
use super::authority_tests::{Placement, Setup, states};
use super::binder::STAND_IN_TYPE;
use super::configfs_pin_tests::{
    MOUNT_FAILED, NO_CHROOT, NO_MOUNT, in_a_copy_by, mount_code, own_user_namespace,
};
use super::fixture::{Fixture, host_at, not_run, run_body};
use super::local_fs::{self, Magic};
use super::{Host, OwnerLock};
use crate::failover::admission::AdmissionError;
use crate::failover::fresh::tests::{self, Card, Log};
use crate::failover::fresh::{Check, LocalRecords, Refusals};
use crate::failover::identity::Key;
use crate::failover::poll::Holder;
use crate::failover::record::LocalRecord;
use crate::failover::restart::{Failed, Local, LocalSource};
use crate::storage::store::StoreError;
use crate::storage::store::sim::Arm;
use crate::storage::store_tests::{client, shard};

const DEADLINE: Duration = Duration::from_secs(60);
/// The forked copies of a case share one cutoff: `DEADLINE - STOP` from the start of the case's body.
const STOP: Duration = Duration::from_secs(10);

const NO_LAYOUT: i32 = 31;
const NO_LOCK: i32 = 32;
const NOT_SHOWN: i32 = 33;
const OTHER_REFUSAL: i32 = 34;
const NO_RECORD: i32 = 35;
const NOT_PLACED: i32 = 36;
const VERDICT_CHANGED: i32 = 37;
const RECORD_CHANGED: i32 = 38;
const MARKER_CHANGED: i32 = 39;
const READ_CHANGED: i32 = 40;
const NOT_TYPED: i32 = 41;
const LOCK_TAKEN: i32 = 42;
const NOT_ADMITTED: i32 = 43;
const COVERED: i32 = 44;
const COVERED_LAST: i32 = COVERED + 3;
/// A row whose reading differs exits with `ROW + 4 * index + 2 * path + lock`. `path` and `lock` are 1 for a
/// check that admitted the row's directory.
/// `ROW` exceeds Rust's default panic exit code (101).
const ROW: i32 = 110;

struct Root(PathBuf, (u64, u64));

impl Drop for Root {
    fn drop(&mut self) {
        let stands = fs::symlink_metadata(&self.0).map(|found| (found.dev(), found.ino()));
        let removed = match stands {
            Ok(found) if found == self.1 => fs::remove_dir_all(&self.0),
            Ok(_) => Err(io::Error::other(
                "another directory than the one made stands at the scratch root's name",
            )),
            Err(error) => Err(error),
        };
        if !std::thread::panicking() {
            removed.unwrap();
        }
    }
}

fn layout(name: &str) -> Root {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let made = crate::scratch::own_dir(&states(owner), name, 0o700);
    let identity = fs::symlink_metadata(&made).unwrap();
    let mut root = Root(made, (identity.dev(), identity.ino()));
    let made = [
        ("proc", 0o755),
        ("run", 0o755),
        ("var/run", 0o755),
        ("mnt/disk", 0o755),
        ("disk/state", 0o700),
        ("plain/state", 0o700),
        ("plain/covered", 0o700),
        ("srv/kestrike/state", 0o700),
        ("fixture", 0o700),
    ];
    for (at, mode) in made {
        let mut builder = fs::DirBuilder::new();
        builder.mode(mode).recursive(true);
        builder.create(root.0.join(at)).unwrap();
    }
    root.0 = fs::canonicalize(&root.0).unwrap();
    root
}

fn in_memory(root: &Path) -> bool {
    let held = fs::File::open(root).unwrap();
    let kind = local_fs::type_of(held.as_fd()).unwrap();
    kind == libc::TMPFS_MAGIC
}

fn typed(path: &Path, kind: Magic) -> Result<(), i32> {
    let held = fs::File::open(path).map_err(|_| NO_LAYOUT)?;
    match local_fs::type_of(held.as_fd()) {
        Ok(found) if found == kind => Ok(()),
        _ => Err(NOT_TYPED),
    }
}

fn mount_point(at: &Path) -> Result<(), i32> {
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o755).recursive(true);
    builder.create(at).map_err(|_| NO_LAYOUT)
}

fn in_memory_at(kind: &CStr, at: &str) -> Result<(), i32> {
    let at = Path::new(at);
    mount_point(at)?;
    mount_code(Path::new("none"), at, kind, 0)?;
    // Mode 0755 removes group and other write access from the default `tmpfs` root mode (1777).
    fs::set_permissions(at, fs::Permissions::from_mode(0o755)).map_err(|_| NO_LAYOUT)?;
    private(&at.join("state"))
}

fn private(path: &Path) -> Result<(), i32> {
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700).create(path).map_err(|_| NO_LAYOUT)
}

fn entered(root: &Path, root_mount: bool) -> Result<(), i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    if root_mount {
        mount_code(root, root, c"", libc::MS_BIND)?;
    }
    let binds = libc::MS_BIND | libc::MS_REC;
    mount_code(Path::new("/proc"), &root.join("proc"), c"", binds)?;
    for at in ["run", "var/run"] {
        mount_code(Path::new("none"), &root.join(at), c"tmpfs", 0)?;
        let mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(root.join(at), mode).map_err(|_| NO_LAYOUT)?;
    }
    let path = CString::new(root.as_os_str().as_bytes()).map_err(|_| NO_LAYOUT)?;
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    if unsafe { libc::chroot(path.as_ptr()) } != 0 || std::env::set_current_dir("/").is_err() {
        return Err(NO_CHROOT);
    }
    Ok(())
}

fn same(first: &str, second: &str) -> bool {
    let read = |path: &str| fs::metadata(path).map(|meta| (meta.dev(), meta.ino()));
    matches!((read(first), read(second)), (Ok(first), Ok(second)) if first == second)
}

fn bound(from: &str, at: &str) -> Result<(), i32> {
    mount_point(Path::new(at))?;
    mount_code(Path::new(from), Path::new(at), c"", libc::MS_BIND)?;
    if same(from, at) {
        Ok(())
    } else {
        Err(NOT_SHOWN)
    }
}

fn verdict(checked: Result<u32, AdmissionError>) -> Result<bool, i32> {
    match checked {
        Ok(_) => Ok(true),
        Err(AdmissionError::StateDirectory) => Ok(false),
        Err(_) => Err(OTHER_REFUSAL),
    }
}

/// Each row gives the state directory path, the expected verdict for both checks, an optional expected
/// `fstatfs` type, and a layout description.
const ROWS: [(&str, bool, Option<Magic>, &str); 11] = [
    (
        "/mnt/disk/state",
        true,
        None,
        "a disk directory shown below `/run` and again at `/mnt/disk`, by its path under `/mnt`",
    ),
    (
        "/srv/kestrike",
        true,
        None,
        "a disk directory bound below `/var/run`, by its path under `/srv`",
    ),
    (
        "/srv/kestrike/state",
        true,
        None,
        "a directory under a disk directory bound below `/var/run`, by its path under `/srv`",
    ),
    (
        "/plain/state",
        true,
        None,
        "a directory of the disk that holds the root of a plain `chroot` whose `/run` is a mount",
    ),
    (
        "/mem/tmpfs/disk/state",
        true,
        None,
        "a directory under a disk directory bound below a `tmpfs` mounted outside both roots",
    ),
    (
        "/run/media/disk/state",
        false,
        None,
        "a disk directory shown below `/run`, by its path under `/run`",
    ),
    (
        "/var/run/kestrike",
        false,
        None,
        "a disk directory bound below `/var/run`, by its path under `/var/run`",
    ),
    (
        "/var/run/kestrike/state",
        false,
        None,
        "a directory under a disk directory bound below `/var/run`, by its path under `/var/run`",
    ),
    (
        "/mem/tmpfs/state",
        false,
        Some(libc::TMPFS_MAGIC),
        "a directory of a `tmpfs` mounted outside both roots",
    ),
    (
        "/mem/ramfs/state",
        false,
        Some(RAMFS_MAGIC),
        "a directory of a `ramfs` mounted outside both roots",
    ),
    (
        "/srv/volatile",
        false,
        Some(libc::TMPFS_MAGIC),
        "a directory of the `tmpfs` at `/run` bound at `/srv/volatile`, by its path under `/srv`",
    ),
];

fn disk_typed(_: BorrowedFd<'_>) -> io::Result<Magic> {
    Ok(libc::XFS_SUPER_MAGIC)
}

fn locked(path: &Path, kind: Option<Magic>) -> Result<OwnerLock, i32> {
    if kind != Some(RAMFS_MAGIC) {
        return OwnerLock::acquire(path).map_err(|_| NO_LOCK);
    }
    let refused = OwnerLock::acquire(path)
        .map(drop)
        .map_err(|error| error.kind());
    let unlocked = fs::symlink_metadata(path.join("bind.lock")).is_err();
    if refused != Err(io::ErrorKind::PermissionDenied) || !unlocked {
        return Err(LOCK_TAKEN);
    }
    STAND_IN_TYPE.set(Some(disk_typed));
    let lock = OwnerLock::acquire(path);
    STAND_IN_TYPE.set(None);
    lock.map_err(|_| NO_LOCK)
}

fn rows_read(root: &Path) -> Result<(), i32> {
    entered(root, false)?;
    bound("/disk", "/run/media/disk")?;
    bound("/disk", "/mnt/disk")?;
    bound("/srv/kestrike", "/var/run/kestrike")?;
    in_memory_at(c"tmpfs", "/mem/tmpfs")?;
    in_memory_at(c"ramfs", "/mem/ramfs")?;
    bound("/plain", "/mem/tmpfs/disk")?;
    private(Path::new("/run/kestrike"))?;
    bound("/run/kestrike", "/srv/volatile")?;
    for (index, (path, admitted, kind, _)) in ROWS.iter().enumerate() {
        let path = Path::new(path);
        if let Some(kind) = kind {
            typed(path, *kind)?;
        }
        let by_path = verdict(authority_directory(path))?;
        let lock = locked(path, *kind)?;
        let by_lock = verdict(lock.check_authority_directory())?;
        if (by_path, by_lock) != (*admitted, *admitted) {
            let index = i32::try_from(index).map_err(|_| NO_LAYOUT)?;
            return Err(ROW + 4 * index + 2 * i32::from(by_path) + i32::from(by_lock));
        }
    }
    Ok(())
}

fn covered(root: &Path) -> Result<(), i32> {
    entered(root, false)?;
    let state = Path::new("/plain/covered");
    let lock = OwnerLock::acquire(state).map_err(|_| NO_LOCK)?;
    let read = |lock: &OwnerLock| -> Result<(bool, bool), i32> {
        let by_path = verdict(authority_directory(state))?;
        Ok((by_path, verdict(lock.check_authority_directory())?))
    };
    if read(&lock)? != (true, true) {
        return Err(NOT_ADMITTED);
    }
    mount_code(Path::new("none"), state, c"tmpfs", 0)?;
    fs::set_permissions(state, fs::Permissions::from_mode(0o700)).map_err(|_| NO_LAYOUT)?;
    typed(state, libc::TMPFS_MAGIC)?;
    match read(&lock)? {
        (false, false) => Ok(()),
        (by_path, by_lock) => Err(COVERED + 2 * i32::from(by_path) + i32::from(by_lock)),
    }
}

#[derive(Clone, Copy)]
enum Moment {
    FailedWrite,
    /// An activation whose bump ends unknown, with the mount made ahead of that refusal's retention.
    UnknownBump,
}

/// `Placing` binds `/srv`, which holds the state directory, at `/run/media` once, ahead of the first call of
/// `retain_refusal`.
struct Placing<'a> {
    records: FreshRecords<'a>,
    placed: Option<Result<(), i32>>,
}

impl LocalRecords for Placing<'_> {
    fn persist(
        &mut self,
        holder: &Holder,
        attempt: u32,
        key: Key,
    ) -> Result<LocalRecord, AdmissionError> {
        self.records.persist(holder, attempt, key)
    }

    fn retain_refusal(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        if self.placed.is_none() {
            self.placed = Some(bound("/srv", "/run/media"));
        }
        self.records.retain_refusal(record)
    }
}

fn activation(root: &Path, host: &Host, moment: Moment) -> Result<(), i32> {
    entered(root, true)?;
    let state = Path::new("/srv/kestrike");
    let record = tests::local_record();
    let mut lock = OwnerLock::acquire(state).map_err(|_| NO_LOCK)?;
    let mappings = super::mappings_tests::sample(None);
    mappings
        .write(&state.join("mappings"))
        .map_err(|_| NO_RECORD)?;
    lock.persist_local(&record).map_err(|_| NO_RECORD)?;
    let seeded = fs::read(state.join("authority")).map_err(|_| NO_RECORD)?;
    let store = tests::store(tests::shard_record(0), tests::volume_record());
    let mut card = Card::new(&Log::default());
    let refusal = match moment {
        Moment::FailedWrite => {
            card.fail = Some("write");
            Check::Write(Failed(None))
        }
        Moment::UnknownBump => {
            (0..3).for_each(|_| store.schedule(Arm::Pass));
            tests::lose_first_bump(&store, Arm::Hold);
            Check::Bump(StoreError::Unknown)
        }
    };
    let mut local = Placing {
        records: FreshRecords {
            lock: &lock,
            host,
            metadata: &Placement,
            binding: record.binding().clone(),
            key: record.pair().key,
        },
        placed: None,
    };
    let ran = tests::fresh_of(shard(), tests::holder()).run(
        &mut client(&store),
        &mut tests::plane(),
        &mut local,
        &mut card,
        &mut Refusals::default(),
    );
    local.placed.ok_or(NOT_PLACED)??;
    if !matches!(ran, Err(refused) if refused.check == refusal) {
        return Err(VERDICT_CHANGED);
    }
    if fs::read(state.join("authority")).ok() != Some(seeded) {
        return Err(RECORD_CHANGED);
    }
    let marker = refusal_name(record.binding(), record.pair().key.incarnation());
    if !state.join(marker).exists() {
        return Err(MARKER_CHANGED);
    }
    if lock.local() != Err(Local::Retained) {
        return Err(READ_CHANGED);
    }
    Ok(())
}

fn code(outcome: Result<(), i32>) -> i32 {
    outcome.err().unwrap_or(0)
}

/// The copy drops `Fixture` and `Setup` with both bind mounts active in its mount namespace; the parent removes
/// both trees in its original mount namespace.
fn dropped_over_a_bind(outside: &Path, made: &mut Option<(Fixture, Setup)>) -> Result<(), i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let (fixture, setup) = made.as_ref().ok_or(NO_LAYOUT)?;
    for tree in [&fixture.root, &setup.state] {
        let (outside, at) = (outside.to_str().ok_or(NO_LAYOUT)?, tree.join("bound"));
        bound(outside, at.to_str().ok_or(NO_LAYOUT)?)?;
    }
    let dropped = || drop(made.take());
    let _torn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(dropped));
    Ok(())
}

/// `judged` returns whether the copy ended at a mount that the host refused, and panics for every other code than 0.
/// For the copy's code of a refused user namespace, of a refused write of its ID maps and of a refused `chroot`,
/// `in_a_copy_by` panics ahead of it.
fn judged(copy: &str, code: i32) -> bool {
    let row = usize::try_from(code - ROW).ok().map(|at| (at / 4, at % 4));
    let failed = match (code, row) {
        (0, _) => return false,
        (NO_MOUNT, _) => return true,
        (MOUNT_FAILED, _) => "premise: a mount fails with an error other than a refusal".to_owned(),
        (NO_LAYOUT, _) => "premise: a directory of the layout is made".to_owned(),
        (NO_LOCK, _) => "premise: the owner lock of the state directory is taken".to_owned(),
        (NOT_SHOWN, _) => {
            "premise: a bind shows its source directory at its mount point".to_owned()
        }
        (OTHER_REFUSAL, _) => "a check refused with another error than `StateDirectory`".to_owned(),
        (NO_RECORD, _) => {
            "premise: the mappings file and the authority record are written".to_owned()
        }
        (NOT_PLACED, _) => {
            "premise: the run reaches the call ahead of which the mount is made".to_owned()
        }
        (VERDICT_CHANGED, _) => {
            "the run ends with another verdict than without the mount".to_owned()
        }
        (RECORD_CHANGED, _) => "the authority record is removed or changed".to_owned(),
        (MARKER_CHANGED, _) => "the refusal marker of the run's refusal is absent".to_owned(),
        (READ_CHANGED, _) => {
            "the lock's read of the local record differs from the verdict's".to_owned()
        }
        (NOT_TYPED, _) => {
            "premise: `fstatfs` reports the type a row names for its directory".to_owned()
        }
        (LOCK_TAKEN, _) => {
            "the owner lock's acquisition on the `ramfs` directory returns another result than \
             `PermissionDenied`, or leaves a `bind.lock`"
                .to_owned()
        }
        (NOT_ADMITTED, _) => {
            "premise: both checks admit the disk directory ahead of the mount over it".to_owned()
        }
        (COVERED..=COVERED_LAST, _) => {
            let admitted = code - COVERED;
            format!(
                "a `tmpfs` mounted over a locked disk directory: (the path's check, the lock's check) \
                 admit it as ({}, {}), where both read false",
                admitted & 2 != 0,
                admitted & 1 != 0
            )
        }
        (_, Some((index, admitted))) if index < ROWS.len() => {
            let (path, expected, _, layout) = ROWS[index];
            format!(
                "{layout}: (the path's check, the lock's check) admit `{path}` as ({}, {}), where both \
                 read {expected}",
                admitted & 2 != 0,
                admitted & 1 != 0
            )
        }
        _ => format!("exited {code}"),
    };
    panic!("{copy}: {failed}");
}

const REFUSED: &str = "this host refuses a mount in a user and mount namespace";
const IN_MEMORY: &str = "the scratch directory stands on a tmpfs";

#[test]
fn both_checks_refuse_a_tmpfs_or_ramfs_state_directory_and_admit_a_disk_directory_outside_run() {
    run_body(
        "bind::authority_mounts_tests::both_checks_refuse_a_tmpfs_or_ramfs_state_directory_and_admit_a_disk_directory_outside_run",
        DEADLINE,
        || judged_in_a_copy("mounted-rows", "the copy that reads the rows", rows_read),
    );
}

/// The path's check judges the `tmpfs` root that the path reaches. The lock's check refuses the path, which
/// names another directory than the covered disk directory the lock holds.
#[test]
fn both_checks_refuse_a_locked_disk_state_directory_that_a_tmpfs_is_mounted_over() {
    run_body(
        "bind::authority_mounts_tests::both_checks_refuse_a_locked_disk_state_directory_that_a_tmpfs_is_mounted_over",
        DEADLINE,
        || {
            judged_in_a_copy(
                "mounted-cover",
                "the copy that covers the state directory",
                covered,
            )
        },
    );
}

fn judged_in_a_copy(name: &str, copy: &str, run: fn(&Path) -> Result<(), i32>) {
    let until = Instant::now() + (DEADLINE - STOP);
    let root = layout(name);
    let memory = in_memory(&root.0);
    let outcome = (!memory).then(|| in_a_copy_by(until, || code(run(&root.0))));
    drop(root);
    match outcome {
        None => not_run(IN_MEMORY),
        Some(outcome) if judged(copy, outcome) => not_run(REFUSED),
        Some(_) => {}
    }
}

#[test]
fn a_mount_during_a_fresh_activation_or_a_refusal_s_handling_changes_no_verdict_and_no_record() {
    run_body(
        "bind::authority_mounts_tests::a_mount_during_a_fresh_activation_or_a_refusal_s_handling_changes_no_verdict_and_no_record",
        DEADLINE,
        || {
            let until = Instant::now() + (DEADLINE - STOP);
            let copies = [
                (
                    "a failed activation write, the mount ahead of the refusal's retention",
                    Moment::FailedWrite,
                ),
                (
                    "an unknown bump, the mount ahead of the refusal's retention",
                    Moment::UnknownBump,
                ),
            ];
            let mut refused = false;
            for (copy, moment) in copies {
                let root = layout("mounted-activation");
                if in_memory(&root.0) {
                    return not_run(IN_MEMORY);
                }
                let fixture = Fixture::under(&root.0.join("fixture"), 512);
                let inside = Path::new("/").join(fixture.root.strip_prefix(&root.0).unwrap());
                let host = host_at(&inside);
                let outcome = in_a_copy_by(until, || code(activation(&root.0, &host, moment)));
                drop(fixture);
                drop(root);
                refused |= judged(copy, outcome);
            }
            if refused {
                not_run(REFUSED);
            }
        },
    );
}

#[test]
fn the_drops_of_a_fixture_and_a_setup_remove_their_trees_where_no_mount_point_stands_in_them() {
    let (fixture, setup) = (Fixture::new(512), Setup::new());
    let trees = [
        fixture.root.clone(),
        setup.state.parent().unwrap().to_owned(),
    ];
    assert!(
        trees.iter().all(|tree| tree.is_dir()),
        "premise: both trees stand ahead of the drops"
    );
    drop((fixture, setup));
    for tree in trees {
        let found = fs::symlink_metadata(&tree).map(drop);
        assert_eq!(
            found.map_err(|error| error.kind()),
            Err(io::ErrorKind::NotFound),
            "{}",
            tree.display()
        );
    }
}

#[test]
fn a_directory_bound_below_a_fixture_s_tree_and_a_setup_s_keeps_its_file_behind_their_drops() {
    run_body(
        "bind::authority_mounts_tests::a_directory_bound_below_a_fixture_s_tree_and_a_setup_s_keeps_its_file_behind_their_drops",
        DEADLINE,
        || {
            let until = Instant::now() + (DEADLINE - STOP);
            let root = layout("bound-below");
            let outside = root.0.join("plain");
            fs::write(outside.join("kept"), "kept").unwrap();
            let mut made = Some((Fixture::new(512), Setup::new()));
            let outcome = in_a_copy_by(until, || code(dropped_over_a_bind(&outside, &mut made)));
            let kept = fs::read(outside.join("kept")).ok();
            drop(made);
            drop(root);
            assert_eq!(
                kept.as_deref(),
                Some(&b"kept"[..]),
                "the file of the directory that the copy bound below both trees ahead of their drops"
            );
            if judged(
                "the copy that drops a fixture and a setup over a bind",
                outcome,
            ) {
                not_run(REFUSED);
            }
        },
    );
}

#[test]
fn the_scratch_root_s_guard_leaves_another_directory_that_stands_at_the_root_s_name() {
    let root = layout("guarded-root");
    let at = root.0.clone();
    let mut aside = at.clone().into_os_string();
    aside.push(".aside");
    let aside = PathBuf::from(aside);
    fs::rename(&at, &aside).unwrap();
    fs::create_dir(&at).unwrap();
    fs::write(at.join("kept"), "").unwrap();
    let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(root)));
    let kept = at.join("kept").is_file();
    drop(fs::remove_dir_all(&at));
    fs::remove_dir_all(&aside).unwrap();
    assert_eq!(
        (dropped.is_err(), kept),
        (true, true),
        "(the guard's drop reported the directory it left, the file of the directory that took the root's \
         name stands)"
    );
}
