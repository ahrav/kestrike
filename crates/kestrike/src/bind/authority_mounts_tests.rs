//! The tests run `authority_directory` and `OwnerLock::check_authority_directory` on real mounts.

use std::ffi::CString;
use std::fs;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::authority::{FreshRecords, authority_directory, refusal_name};
use super::authority_tests::{Placement, states};
use super::configfs_pin_tests::{
    MOUNT_FAILED, NO_CHROOT, NO_MOUNT, in_a_copy_by, mount_code, own_user_namespace,
};
use super::fixture::{Fixture, host_at, not_run, run_body};
use super::{Host, OwnerLock};
use crate::failover::admission::AdmissionError;
use crate::failover::fresh::tests::{self, Card, Log};
use crate::failover::fresh::{Check, LocalRecords, Refusals};
use crate::failover::identity::Key;
use crate::failover::poll::Holder;
use crate::failover::record::LocalRecord;
use crate::failover::restart::{Local, LocalSource};
use crate::storage::store::StoreError;
use crate::storage::store::sim::Arm;
use crate::storage::store_tests::{client, shard};

const DEADLINE: Duration = Duration::from_secs(60);
/// The forked copies of a case share one cutoff: `DEADLINE - STOP` from the start of the case's body.
const STOP: Duration = Duration::from_secs(10);

const NO_NAMESPACE: i32 = 30;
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
/// A row whose reading differs exits with `ROW + 4 * index + 2 * path + lock`. `path` and `lock` are 1 for a
/// check that admitted the row's directory.
const ROW: i32 = 64;

fn layout(name: &str) -> PathBuf {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let root = crate::scratch::own_dir(&states(owner), name, 0o755);
    let made = [
        ("proc", 0o755),
        ("run", 0o755),
        ("var/run", 0o755),
        ("mnt/disk", 0o755),
        ("disk/state", 0o700),
        ("srv/kestrike/state", 0o700),
        ("fixture", 0o700),
    ];
    for (at, mode) in made {
        let mut builder = fs::DirBuilder::new();
        builder.mode(mode).recursive(true);
        builder.create(root.join(at)).unwrap();
    }
    fs::canonicalize(root).unwrap()
}

fn in_memory(root: &Path) -> bool {
    let held = fs::File::open(root).unwrap();
    let kind = super::local_fs::type_of(held.as_fd()).unwrap();
    kind == libc::TMPFS_MAGIC
}

fn entered(root: &Path, root_mount: bool) -> Result<(), i32> {
    own_user_namespace(libc::CLONE_NEWNS).map_err(|_| NO_NAMESPACE)?;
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
    fs::create_dir_all(at).map_err(|_| NO_LAYOUT)?;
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

/// Each row: the state directory's path, whether both checks admit it, and its layout. `/disk` is bound at
/// `/run/media/disk` and at `/mnt/disk`, and `/srv/kestrike` at `/var/run/kestrike`.
const ROWS: [(&str, bool, &str); 6] = [
    (
        "/mnt/disk/state",
        true,
        "a disk directory shown below `/run` and again at `/mnt/disk`, by its path under `/mnt`",
    ),
    (
        "/srv/kestrike",
        true,
        "a disk directory bound below `/var/run`, by its path under `/srv`",
    ),
    (
        "/srv/kestrike/state",
        true,
        "a directory under a disk directory bound below `/var/run`, by its path under `/srv`",
    ),
    (
        "/run/media/disk/state",
        false,
        "a disk directory shown below `/run`, by its path under `/run`",
    ),
    (
        "/var/run/kestrike",
        false,
        "a disk directory bound below `/var/run`, by its path under `/var/run`",
    ),
    (
        "/var/run/kestrike/state",
        false,
        "a directory under a disk directory bound below `/var/run`, by its path under `/var/run`",
    ),
];

fn rows_read(root: &Path) -> Result<(), i32> {
    entered(root, false)?;
    bound("/disk", "/run/media/disk")?;
    bound("/disk", "/mnt/disk")?;
    bound("/srv/kestrike", "/var/run/kestrike")?;
    for (index, (path, admitted, _)) in ROWS.iter().enumerate() {
        let path = Path::new(path);
        let by_path = verdict(authority_directory(path))?;
        let lock = OwnerLock::acquire(path).map_err(|_| NO_LOCK)?;
        let by_lock = verdict(lock.check_authority_directory())?;
        if (by_path, by_lock) != (*admitted, *admitted) {
            let index = i32::try_from(index).map_err(|_| NO_LAYOUT)?;
            return Err(ROW + 4 * index + 2 * i32::from(by_path) + i32::from(by_lock));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Moment {
    /// A completed activation, with the mount made ahead of its retention's directory check.
    Retention,
    /// A completed activation, with the mount made ahead of its release's directory check.
    Release,
    /// An activation whose bump ends unknown, with the mount made ahead of that refusal's retention.
    UnknownBump,
}

/// `Placing` binds `/srv`, which holds the state directory, at `/run/media` once, ahead of the first call of
/// `retain_refusal`, or of `release_refusal` where `ahead_of_release` is set.
struct Placing<'a> {
    records: FreshRecords<'a>,
    ahead_of_release: bool,
    placed: Option<Result<(), i32>>,
}

impl Placing<'_> {
    fn place(&mut self) {
        if self.placed.is_none() {
            self.placed = Some(bound("/srv", "/run/media"));
        }
    }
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
        if !self.ahead_of_release {
            self.place();
        }
        self.records.retain_refusal(record)
    }

    fn release_refusal(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        if self.ahead_of_release {
            self.place();
        }
        self.records.release_refusal(record)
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
    let unknown = matches!(moment, Moment::UnknownBump);
    if unknown {
        for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Hold] {
            store.schedule(arm);
        }
    }
    let mut local = Placing {
        records: FreshRecords {
            lock: &lock,
            host,
            metadata: &Placement,
            binding: record.binding().clone(),
            key: record.pair().key,
        },
        ahead_of_release: matches!(moment, Moment::Release),
        placed: None,
    };
    let ran = tests::fresh_of(shard(), tests::holder()).run(
        &mut client(&store),
        &mut tests::plane(),
        &mut local,
        &mut Card::new(&Log::default()),
        &mut Refusals::default(),
    );
    local.placed.ok_or(NOT_PLACED)??;
    match ran {
        Ok(_) if !unknown => {}
        Err(refused) if unknown && refused.check == Check::Bump(StoreError::Unknown) => {}
        _ => return Err(VERDICT_CHANGED),
    }
    if fs::read(state.join("authority")).ok() != Some(seeded) {
        return Err(RECORD_CHANGED);
    }
    let marker = refusal_name(record.binding(), record.pair().key.incarnation());
    if state.join(marker).exists() != unknown {
        return Err(MARKER_CHANGED);
    }
    let read = if unknown {
        Err(Local::Retained)
    } else {
        Ok(record)
    };
    if lock.local() != read {
        return Err(READ_CHANGED);
    }
    Ok(())
}

fn code(outcome: Result<(), i32>) -> i32 {
    outcome.err().unwrap_or(0)
}

/// `judged` returns whether the copy ended at a refusal of the host, and panics for every other code than 0.
fn judged(copy: &str, code: i32) -> bool {
    let row = usize::try_from(code - ROW).ok().map(|at| (at / 4, at % 4));
    let failed = match (code, row) {
        (0, _) => return false,
        (NO_NAMESPACE | NO_MOUNT, _) => return true,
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
        (MARKER_CHANGED, _) => {
            "the refusal marker stands where the run completed, or is absent".to_owned()
        }
        (READ_CHANGED, _) => {
            "the lock's read of the local record differs from the verdict's".to_owned()
        }
        (_, Some((index, admitted))) if index < ROWS.len() => {
            let (path, expected, layout) = ROWS[index];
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

const REFUSED: &str = "this host refuses a user namespace, a mount namespace or a mount in them";
const IN_MEMORY: &str = "the scratch directory stands on a tmpfs";

#[test]
fn both_checks_admit_a_disk_directory_by_a_path_outside_run_and_refuse_it_by_a_path_under_run() {
    run_body(
        "bind::authority_mounts_tests::both_checks_admit_a_disk_directory_by_a_path_outside_run_and_refuse_it_by_a_path_under_run",
        DEADLINE,
        || {
            let until = Instant::now() + (DEADLINE - STOP);
            let root = layout("mounted-rows");
            let memory = in_memory(&root);
            let outcome = (!memory).then(|| in_a_copy_by(until, || code(rows_read(&root))));
            fs::remove_dir_all(&root).unwrap();
            match outcome {
                None => not_run(IN_MEMORY),
                Some(outcome) if judged("the copy that reads the rows", outcome) => {
                    not_run(REFUSED)
                }
                Some(_) => {}
            }
        },
    );
}

#[test]
fn a_mount_made_during_a_fresh_activation_or_a_refusal_s_handling_changes_no_verdict_and_removes_no_record()
 {
    run_body(
        "bind::authority_mounts_tests::a_mount_made_during_a_fresh_activation_or_a_refusal_s_handling_changes_no_verdict_and_removes_no_record",
        DEADLINE,
        || {
            let until = Instant::now() + (DEADLINE - STOP);
            let copies = [
                (
                    "a completed activation, the mount ahead of its retention",
                    Moment::Retention,
                ),
                (
                    "a completed activation, the mount ahead of its release",
                    Moment::Release,
                ),
                (
                    "an unknown bump, the mount ahead of the refusal's retention",
                    Moment::UnknownBump,
                ),
            ];
            let mut refused = false;
            for (copy, moment) in copies {
                let root = layout("mounted-activation");
                if in_memory(&root) {
                    fs::remove_dir_all(&root).unwrap();
                    return not_run(IN_MEMORY);
                }
                let fixture = Fixture::under(&root.join("fixture"), 512);
                let inside = Path::new("/").join(fixture.root.strip_prefix(&root).unwrap());
                let host = host_at(&inside);
                let outcome = in_a_copy_by(until, || code(activation(&root, &host, moment)));
                drop(fixture);
                fs::remove_dir_all(&root).unwrap();
                refused |= judged(copy, outcome);
            }
            if refused {
                not_run(REFUSED);
            }
        },
    );
}
