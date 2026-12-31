//! Cases over the soak store, each in a state directory the test creates: successive runs take increasing
//! sessions, a lost or rolled-back record refuses with no write, a record or directory other than a private file
//! refuses, and each write arm commits only on its condition.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use crate::bind::configfs_pin_tests::in_a_copy_by;
use crate::bind::fixture::{Live, run_body};
use crate::bind::record_step::{RecordStep, SCRIPT, Scripted, scripted_run};
use crate::failover::records::Record;
use crate::storage::store::Tracked;

#[path = "store_aside_tests.rs"]
mod aside;
#[path = "store_failed_sync_tests.rs"]
pub(super) mod failed_sync;
#[path = "store_record_mount_tests.rs"]
mod record_mount;

/// A fresh private state directory: created exclusively, so the test owns everything under it.
pub(in crate::soak) fn state(name: &str) -> PathBuf {
    // The state directory check refuses a parent writable by others, as a shared temporary directory is.
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")))
        .join(".tmp/kestrike-soak-store-tests");
    let owner = fs::metadata("/proc/self").unwrap().uid();
    crate::bind::prepare_state_dir(&base, owner).unwrap();
    crate::scratch::own_dir(&base, name, 0o700)
}

/// Removes the files the cases leave, one level under `state` and its store directory, then both directories.
pub(in crate::soak) fn remove(state: &Path) {
    let store = state.join("soak-store");
    if fs::symlink_metadata(&store).is_ok_and(|meta| meta.is_dir()) {
        for entry in fs::read_dir(&store).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        fs::remove_dir(&store).unwrap();
    }
    for entry in fs::read_dir(state).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    fs::remove_dir(state).unwrap();
}

pub(in crate::soak) fn shard_record(state: &Path) -> ShardRecord {
    let record = fs::File::open(state.join(STORE_DIR).join("shard-1")).unwrap();
    let item = failed_sync::record_of(&record).expect("a shard record");
    ShardRecord::decode(&item.value).unwrap()
}

/// Field drop order keeps the [`Live`] membership active through the release of `lock`.
pub(in crate::soak) struct Held {
    lock: OwnerLock,
    _live: Live,
}

impl Held {
    /// The [`Live`] membership covers the entire owner-lock acquisition attempt.
    ///
    /// # Errors
    ///
    /// If `OwnerLock::acquire` fails, `acquire` drops the [`Live`] membership before returning the error.
    pub(in crate::soak) fn acquire(state: &Path) -> std::io::Result<Self> {
        let live = Live::enter();
        Ok(Self {
            lock: OwnerLock::acquire(state)?,
            _live: live,
        })
    }
}

impl std::ops::Deref for Held {
    type Target = OwnerLock;

    fn deref(&self) -> &OwnerLock {
        &self.lock
    }
}

impl std::ops::DerefMut for Held {
    fn deref_mut(&mut self) -> &mut OwnerLock {
        &mut self.lock
    }
}

fn lock(state: &Path) -> Held {
    use crate::bind::fixture::{once_free, would_block};
    once_free(|| Held::acquire(state), would_block).unwrap()
}

#[test]
fn the_store_cases_lock_holds_a_spawn_guard_membership_for_the_lock_s_life() {
    let id = "soak::store::tests::the_store_cases_lock_holds_a_spawn_guard_membership_for_the_lock_s_life";
    crate::exact_child::run(id, std::time::Duration::from_secs(60), || {
        use crate::bind::fixture::{EDGES, Edge, memberships};
        let state = state("held-membership");
        let edges = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (noted, probed) = (std::rc::Rc::clone(&edges), state.clone());
        EDGES.set(Some(Box::new(move |edge| {
            let free = OwnerLock::acquire(&probed).map(drop);
            let free = free.map_err(|error| error.kind());
            noted.borrow_mut().push((edge, memberships(), free));
        })));
        let before = memberships();
        let held = lock(&state);
        let holding = memberships();
        let refused = Held::acquire(&state).err().map(|error| error.kind());
        let beside = memberships();
        drop(held);
        let after = memberships();
        drop(EDGES.take());
        remove(&state);
        let would_block = std::io::ErrorKind::WouldBlock;
        assert_eq!(
            (before, holding, refused, beside, after),
            (0, 1, Some(would_block), 1, 0)
        );
        assert_eq!(
            edges.take(),
            [
                (Edge::Start, 0, Ok(())),
                (Edge::Start, 1, Err(would_block)),
                (Edge::End, 2, Err(would_block)),
                (Edge::End, 1, Ok(())),
            ],
            "the owner lock is free where its membership starts and where it ends"
        );
    });
}

fn owner() -> u32 {
    fs::metadata("/proc/self").unwrap().uid()
}

/// Successive runs over one state directory take strictly increasing sessions at generation 1, each from the
/// bump that run made, in a store directory of mode `0o700`; another volume ID refuses, and a lost watermark log
/// refuses.
#[test]
fn successive_soak_runs_take_increasing_sessions() {
    let state = state("runs");
    let mut lock = lock(&state);
    let sessions: Vec<Session> = (0..3)
        .map(|_| volume_session(&mut lock, "vol-0a").unwrap())
        .collect();
    assert!(sessions.iter().all(|s| s.generation().get() == 1));
    assert_eq!(
        sessions.iter().map(|s| s.epoch().get()).collect::<Vec<_>>(),
        [2, 4, 6]
    );
    let dir = fs::symlink_metadata(state.join("soak-store")).unwrap();
    assert!(dir.is_dir() && dir.mode() & 0o777 == 0o700);
    let (dir, owner) = store_dir(&lock).unwrap();
    let mut store = LocalStore::over(dir, owner).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let item = store.read(&key).unwrap().unwrap();
    assert_eq!(item.value.len(), crate::failover::records::SHARD_LEN);
    let record = ShardRecord::decode(&item.value).unwrap();
    assert_eq!(
        (record.reach, record.label, record.binding),
        (Reach::Shared, None, None)
    );
    drop(store);
    assert_eq!(
        volume_session(&mut lock, "vol-0b").unwrap_err(),
        format!("soak store: shard 1 names vol-0a, not vol-0b; {RESTORE}"),
        "the refusal names both volume IDs as text"
    );
    fs::remove_file(state.join("soak-store/watermark")).unwrap();
    assert!(
        volume_session(&mut lock, "vol-0a")
            .unwrap_err()
            .contains("soak watermark")
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_watermark_lost_or_refused_at_the_reload_ends_in_the_restore_step() {
    let rows: [(&str, Option<&[u8]>); 2] = [
        ("reload-lost", None),
        ("reload-refused", Some(b"no watermark\n")),
    ];
    for (case, bytes) in rows {
        let state = state(case);
        let mut lock = lock(&state);
        volume_session(&mut lock, "vol-0a").unwrap();
        let watermark = state.join("soak-store/watermark");
        match bytes {
            None => fs::remove_file(&watermark).unwrap(),
            Some(bytes) => fs::write(&watermark, bytes).unwrap(),
        }
        let refused = volume_session(&mut lock, "vol-0a").unwrap_err();
        assert!(
            refused.starts_with("soak watermark: ") && refused.ends_with(&format!("; {RESTORE}")),
            "{case}: {refused}"
        );
        drop(lock);
        remove(&state);
    }
}

/// Each format 2 slot stores the mark's 52 entry bytes from format 3 followed by a 12-byte digest.
fn format_2_of(log: &[u8]) -> Vec<u8> {
    let mut file = under_version(&log[..64], 2);
    for (index, slot) in (0u32..).zip(log[128..].as_chunks::<128>().0) {
        let mut narrow = [0; 64];
        narrow[..52].copy_from_slice(&slot[..52]);
        let digest = Sha256::new()
            .chain_update(index.to_be_bytes())
            .chain_update(&narrow[..52])
            .finalize();
        narrow[52..].copy_from_slice(&digest[..12]);
        file.extend(narrow);
    }
    file
}

pub(in crate::soak) fn under_version(log: &[u8], version: u16) -> Vec<u8> {
    let mut file = log.to_vec();
    file[4..6].copy_from_slice(&version.to_be_bytes());
    let digest = Sha256::digest(&file[..32]);
    file[32..64].copy_from_slice(&digest);
    file
}

/// The reload preserves every mark when it rewrites a format 2 watermark in format 3. Both runs advance
/// from epoch 2 to epoch 4 and produce byte-identical `watermark`, `shard-1`, and `page-1-0` files.
#[test]
fn a_run_over_the_store_s_own_log_in_format_2_leaves_the_files_of_a_run_over_format_3() {
    let run = |name: &str, narrow: bool| {
        let state = state(name);
        let mut lock = lock(&state);
        let first = volume_session(&mut lock, "vol-0a").unwrap();
        let store = state.join("soak-store");
        if narrow {
            let log = fs::read(store.join("watermark")).unwrap();
            let laid_out = format_2_of(&log);
            assert_eq!(
                2 * laid_out.len(),
                log.len(),
                "control: format 2 halves each slot"
            );
            fs::write(store.join("watermark"), laid_out).unwrap();
        }
        let second = volume_session(&mut lock, "vol-0a").unwrap();
        let files =
            ["watermark", "shard-1", "page-1-0"].map(|file| fs::read(store.join(file)).unwrap());
        drop(lock);
        remove(&state);
        (first.epoch().get(), second.epoch().get(), files)
    };
    let (over_narrow, over_wide) = (run("own-format-2", true), run("own-format-3", false));
    assert_eq!((over_narrow.0, over_narrow.1), (2, 4));
    assert!(
        over_narrow == over_wide,
        "the run over format 2 leaves other sessions or other bytes than the run over format 3"
    );
    assert_eq!(
        over_narrow.2[0][4..6],
        3u16.to_be_bytes(),
        "the log stands in format 3"
    );
}

/// When the header digest matches version 1 or 4, `volume_session` reports the watermark path and the detected
/// version. When a slot byte or the version field changes under format 2's digests, `volume_session` reports
/// the restore step.
#[test]
fn a_whole_watermark_of_an_unread_version_names_the_version_and_its_writer_and_a_torn_one_the_restore_step()
 {
    const COMMITTED: &[u8] = include_bytes!("../storage/store/fixtures/watermark-v3.marks");
    type Planted = fn(&[u8]) -> Vec<u8>;
    let rows: [(&str, Planted, Option<u16>); 5] = [
        (
            "unread-torn",
            |own| {
                let mut torn = own.to_vec();
                torn[70] ^= 1;
                torn
            },
            None,
        ),
        (
            "unread-field",
            |own| {
                let mut torn = own.to_vec();
                torn[5] = 4;
                torn
            },
            None,
        ),
        (
            "unread-4-committed",
            |_| under_version(COMMITTED, 4),
            Some(4),
        ),
        ("unread-4-own", |own| under_version(own, 4), Some(4)),
        ("unread-1-own", |own| under_version(own, 1), Some(1)),
    ];
    for (case, planted, found) in rows {
        let state = state(case);
        let mut lock = lock(&state);
        volume_session(&mut lock, "vol-0a").unwrap();
        let watermark = state.join("soak-store/watermark");
        let shown = watermark.canonicalize().unwrap();
        let planted = planted(&fs::read(&watermark).unwrap());
        fs::write(&watermark, &planted).unwrap();
        let refused = volume_session(&mut lock, "vol-0a").unwrap_err();
        let class_of = |lock: &Held| {
            let (dir, owner) = store_dir(lock).unwrap();
            let volume = VolumeId::new("vol-0a").unwrap();
            match open_typed(dir, owner, &volume, (Reach::Shared, false)) {
                Err(Unopened::Records(_)) => "records",
                Err(Unopened::Other(_)) => "other",
                Ok(_) => "opened",
            }
        };
        let class = class_of(&lock);
        let stands = fs::read(&watermark).unwrap() == planted;
        let typed = |lock: &Held| {
            let (dir, owner) = store_dir(lock).unwrap();
            let volume = VolumeId::new("vol-0a").unwrap();
            match open_typed(dir, owner, &volume, (Reach::Shared, false)) {
                Err(Unopened::Records(text)) => ("records", text),
                Err(Unopened::Other(text)) => ("other", text),
                Ok(_) => ("opened", String::new()),
            }
        };
        crate::bind::UNREAD.set(Some(libc::EMFILE));
        let misplaced_record = typed(&lock);
        let compared = crate::bind::UNREAD.take().is_none();
        let shard = state.join("soak-store/shard-1");
        let flipped: Vec<u8> = fs::read(&shard).unwrap().iter().map(|byte| !byte).collect();
        fs::write(&shard, &flipped).unwrap();
        let unread_record = volume_session(&mut lock, "vol-0a").unwrap_err();
        let unread_class = class_of(&lock);
        crate::storage::store::READ_ERRNO.set(Some(libc::EIO));
        let failed_read = typed(&lock);
        let read = crate::storage::store::READ_ERRNO.take().is_none();
        SLOT_STEPS.set(Some(Box::new(|_, _| {
            crate::bind::UNREAD.set(Some(libc::EMFILE));
            Ok(())
        })));
        let misplaced_log = typed(&lock);
        drop(SLOT_STEPS.take());
        let compared_log = crate::bind::UNREAD.take().is_none();
        let unchanged = fs::read(&watermark).unwrap() == planted;
        let damaged = fs::read(&shard).unwrap() == flipped;
        fs::remove_file(&shard).unwrap();
        let first_run = volume_session(&mut lock, "vol-0a").unwrap_err();
        let first_class = class_of(&lock);
        let unseeded = (fs::read(&watermark).unwrap() == planted, !shard.exists());
        drop(lock);
        remove(&state);
        let expected = match found {
            None => "soak watermark: invalid data; restore the soak store that last attached this volume, or \
                     bind a replacement volume into a new state directory"
                .to_owned(),
            Some(found) => format!(
                "soak watermark {}: format version {found}, this build reads versions 2 and 3; run the binary \
                 that wrote it; the log stands as it was written",
                shown.display()
            ),
        };
        let removal_answers = if found.is_some() { "other" } else { "records" };
        let record_refusal = match found {
            None => format!("soak store: invalid data; {UNREAD_RECORD}"),
            Some(_) => expected.clone(),
        };
        assert_eq!(
            (unread_record, unread_class),
            (record_refusal, removal_answers),
            "{case}: beside a shard record that does not load (the refusal, its class)"
        );
        assert_eq!(
            (failed_read, read, unchanged, damaged),
            (
                (
                    "other",
                    "soak watermark: Input/output error (os error 5)".to_owned()
                ),
                true,
                true,
                true
            ),
            "{case}: beside a shard record that does not load, a log whose read fails with EIO ((the class, the \
             refusal), the load took the fault, the log holds its bytes, the shard record holds the bytes it \
             was damaged to)"
        );
        assert_eq!(
            (misplaced_log, compared_log),
            (
                (
                    "other",
                    format!(
                        "soak watermark: the mount of the file watermark or of its directory could not be read: \
                         Too many open files (os error 24); {UNPLACED}"
                    )
                ),
                true
            ),
            "{case}: beside a shard record that does not load, a log whose mount comparison fails with EMFILE \
             ((the class, the refusal), the log's load took the fault)"
        );
        assert_eq!(
            (misplaced_record, compared),
            (
                (
                    "other",
                    format!(
                        "soak store: the mount of the file shard-1 or of its directory could not be read: Too many \
                         open files (os error 24); {UNPLACED}"
                    )
                ),
                true
            ),
            "{case}: a shard record whose mount comparison fails with EMFILE ((the class, the refusal), the \
             record's open took the fault)"
        );
        assert_eq!(
            (refused, class, stands),
            (expected.clone(), removal_answers, true),
            "{case}: (the refusal, the class a draw's reset reads, the log holds its bytes)"
        );
        assert_eq!(
            (first_run, first_class, unseeded),
            (expected, removal_answers, (true, true)),
            "{case}: with no shard record (the first run's refusal, its class, (the log holds its bytes, no shard \
             record stands))"
        );
    }
}

#[test]
fn a_stage_kept_for_its_own_bytes_takes_its_step_at_the_open_from_one_load_of_the_watermark_beside_it()
 {
    type Fault = &'static std::thread::LocalKey<std::cell::Cell<Option<i32>>>;
    let read: Fault = &crate::storage::store::READ_ERRNO;
    let mount: Fault = &crate::bind::UNREAD;
    let unread_mount = |name: &str| {
        format!(
            "the mount of the file {name} or of its directory could not be read: Too many open files (os error \
             24)"
        )
    };
    let escalate = "keep each file at that name and beneath a mount on it as it stands, restore nothing and \
                    start no further run: escalate with this line, the kernel release (`uname -r`) and what \
                    `findmnt` prints for that name";
    let placement = format!("{}; {escalate}", unread_mount("watermark"));
    let unplaced = format!("its open failed: {}", unread_mount("watermark.tmp"));
    let (exact, proof) = ("watermark.tmp", "bytes its record's proof refuses");
    type Row<'a> = (
        &'a str,
        Option<u16>,
        u32,
        Option<(Fault, i32)>,
        (&'a str, &'a str),
        &'a str,
    );
    let unread_step = "the watermark beside it states format version 4, this build reads versions 2 and 3: keep \
                       both files in place and run the binary that wrote the watermark; where that binary keeps \
                       the entry as well, see RB-bind-volume step 3";
    let rows: [Row<'_>; 6] = [
        (
            "own-stage-read",
            None,
            0o600,
            None,
            (exact, proof),
            "see RB-bind-volume step 3",
        ),
        (
            "own-stage-unread",
            Some(4),
            0o600,
            None,
            (exact, proof),
            unread_step,
        ),
        (
            "own-stage-unread-shared",
            Some(4),
            0o644,
            None,
            (exact, proof),
            unread_step,
        ),
        (
            "own-stage-failed",
            Some(4),
            0o600,
            Some((read, libc::EIO)),
            (exact, proof),
            "keep both files in place: the read of the watermark beside it failed and told no format version: \
             Input/output error (os error 5)",
        ),
        (
            "own-stage-unplaced",
            Some(4),
            0o600,
            Some((mount, libc::EMFILE)),
            (exact, &unplaced),
            escalate,
        ),
        (
            "respelled-stage-misplaced",
            Some(4),
            0o600,
            Some((mount, libc::EMFILE)),
            (
                "WATERMARK.tmp",
                "another spelling of a record's staging name",
            ),
            &placement,
        ),
    ];
    let past = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for (case, version, mode, fault, (name, cause), step) in rows {
        let state = state(case);
        let mut lock = lock(&state);
        volume_session(&mut lock, "vol-0a").unwrap();
        let store = state.join(STORE_DIR);
        let (watermark, stage) = (store.join("watermark"), store.join(name));
        let own = fs::read(&watermark).unwrap();
        let unread = under_version(&own, 4);
        if let Some(version) = version {
            fs::write(&watermark, under_version(&own, version)).unwrap();
        }
        fs::set_permissions(&watermark, fs::Permissions::from_mode(mode)).unwrap();
        let touched = OpenOptions::new().write(true).open(&watermark).unwrap();
        touched.set_modified(past).unwrap();
        drop(touched);
        let held = fs::read(&watermark).unwrap();
        staged(&stage, &unread);
        let shown = store.canonicalize().unwrap();
        if let Some((fault, errno)) = fault {
            fault.set(Some(errno));
        }
        let (dir, owner) = store_dir(&lock).unwrap();
        let volume = VolumeId::new("vol-0a").unwrap();
        let refused = match open_typed(dir, owner, &volume, (Reach::Shared, false)) {
            Err(Unopened::Records(text)) => ("records", text),
            Err(Unopened::Other(text)) => ("other", text),
            Ok(_) => ("opened", String::new()),
        };
        let took = fault.is_none_or(|(fault, _)| fault.take().is_none());
        let stand = (
            fs::read(&watermark).unwrap() == held,
            fs::metadata(&watermark).unwrap().modified().unwrap() == past,
            fs::read(&stage).unwrap() == unread,
        );
        drop(lock);
        remove(&state);
        let line = format!(
            "soak watermark: kept the staging entry {name:?} in {}: {cause}; {step}",
            shown.display()
        );
        assert_eq!(
            (refused, took, stand),
            (("other", line), true, (true, true, true)),
            "{case}: ((the class, the refusal), the open took the fault, (the log holds its bytes, the log keeps \
             the modification time set ahead of the open, the stage holds its bytes))"
        );
    }
}

#[test]
fn a_reload_whose_directory_open_or_sync_fails_with_enoent_refuses_with_that_error_in_the_class_other()
 {
    for step in [RecordStep::DirectoryOpen, RecordStep::DirectorySync] {
        let state = state("reload-directory");
        let mut lock = lock(&state);
        volume_session(&mut lock, "vol-0a").unwrap();
        let watermark = state.join("soak-store/watermark");
        let held = fs::read(&watermark).unwrap();
        let (dir, owner) = store_dir(&lock).unwrap();
        let volume = VolumeId::new("vol-0a").unwrap();
        let outcomes = [(step, Scripted::Errno(libc::ENOENT))];
        let (refused, reached) = scripted_run(
            &outcomes,
            |_| {},
            || match open_typed(dir, owner, &volume, (Reach::Shared, false)) {
                Err(Unopened::Records(text)) => ("records", text),
                Err(Unopened::Other(text)) => ("other", text),
                Ok(_) => ("opened", String::new()),
            },
        );
        let took = reached.contains(&(step, Some(Scripted::Errno(libc::ENOENT))));
        let stands = fs::read(&watermark).unwrap() == held;
        let next = volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get());
        drop(lock);
        remove(&state);
        assert_eq!(
            (refused, took, stands, next),
            (
                (
                    "other",
                    "soak watermark: No such file or directory (os error 2)".to_owned()
                ),
                true,
                true,
                Ok(4)
            ),
            "{step:?}: ((the class, the refusal), the reload reached the step, the log holds its bytes, the \
             next run's session epoch)"
        );
    }
}

#[test]
fn a_watermark_with_a_second_hard_link_names_the_link_and_runs_again_under_one_name() {
    let state = state("watermark-linked");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let (watermark, second) = (
        state.join("soak-store/watermark"),
        state.join("second-name"),
    );
    let held = fs::read(&watermark).unwrap();
    let shard = fs::read(state.join("soak-store/shard-1")).unwrap();
    fs::hard_link(&watermark, &second).unwrap();
    let refused = volume_session(&mut lock, "vol-0a").unwrap_err();
    assert!(
        refused.starts_with("soak watermark: the watermark file has more than one hard link; ")
            && refused.contains("remove its other names")
            && !refused.contains(RESTORE),
        "{refused}"
    );
    assert_eq!(
        (fs::read(&watermark).unwrap(), fs::read(&second).unwrap()),
        (held.clone(), held),
        "the bytes under the watermark's name and under the second name"
    );
    assert_eq!(
        fs::read(state.join("soak-store/shard-1")).unwrap(),
        shard,
        "the refused run leaves the shard record at its version"
    );
    fs::remove_file(&second).unwrap();
    let run = volume_session(&mut lock, "vol-0a").map(|session| session.get());
    assert!(
        run.is_ok(),
        "control: the watermark under one name admits a run: {run:?}"
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_seeded_watermark_with_a_second_hard_link_refuses_the_first_run_ahead_of_its_shard_create() {
    let state = state("watermark-linked-seeded");
    let mut lock = lock(&state);
    let (dir, _) = store_dir(&lock).unwrap();
    FileLog::new(dir.at("watermark"))
        .unwrap()
        .record(&Watermark::default())
        .unwrap();
    let (watermark, second) = (
        state.join("soak-store/watermark"),
        state.join("second-name"),
    );
    let held = fs::read(&watermark).unwrap();
    fs::hard_link(&watermark, &second).unwrap();
    let refused = volume_session(&mut lock, "vol-0a").unwrap_err();
    let entries = fs::read_dir(state.join(STORE_DIR)).unwrap();
    let entries: BTreeSet<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
    assert!(
        refused.starts_with("soak watermark: the watermark file has more than one hard link; ")
            && !refused.contains(RESTORE),
        "{refused}"
    );
    assert_eq!(
        (fs::read(&watermark).unwrap(), fs::read(&second).unwrap()),
        (held.clone(), held),
        "the bytes under the watermark's name and under the second name"
    );
    assert_eq!(
        entries,
        BTreeSet::from(["watermark".into()]),
        "the refused run creates no record"
    );
    fs::remove_file(&second).unwrap();
    let first = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!(
        (first.generation().get(), first.epoch().get()),
        (1, 2),
        "control: the seeded watermark under one name admits the first run"
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_watermark_linked_behind_a_client_s_open_fails_the_bump_s_raise_and_withdraws_the_client() {
    let state = state("watermark-linked-late");
    let mut lock = lock(&state);
    let Opened { mut client, .. } = volume_open(&mut lock, "vol-0a", Reach::Shared).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let read = client.read::<ShardRecord>(key).unwrap();
    let (watermark, second) = (
        state.join("soak-store/watermark"),
        state.join("second-name"),
    );
    let held = fs::read(&watermark).unwrap();
    fs::hard_link(&watermark, &second).unwrap();
    let bumped = client.bump(&read).map(|_| ());
    let next = client.read::<ShardRecord>(key).map(|_| ());
    drop(client);
    let mut store =
        LocalStore::over(HeldDir::open(&state.join(STORE_DIR)).unwrap(), owner()).unwrap();
    let stored = store.read(&key).unwrap().map(|item| item.version);
    drop(store);
    assert_eq!(
        (bumped, next, stored),
        (
            Err(StoreError::Log),
            Err(StoreError::Withdrawn),
            read.version().next()
        ),
        "the bump, the client's next request and the shard record's stored version"
    );
    assert_eq!(
        (fs::read(&watermark).unwrap(), fs::read(&second).unwrap()),
        (held.clone(), held),
        "the bytes under the watermark's name and under the second name"
    );
    fs::remove_file(&second).unwrap();
    let run = volume_session(&mut lock, "vol-0a").map(|session| session.get());
    assert!(
        run.is_ok(),
        "control: the watermark under one name admits a run of a new client: {run:?}"
    );
    drop(lock);
    remove(&state);
}

/// With the shard record absent, a watermark holding the shard's mark and a watermark that fails its digest each
/// refuse before any write: the watermark keeps its bytes and no shard record appears.
#[test]
fn an_absent_shard_beside_a_watermark_refuses_with_no_write() {
    let state = state("absent");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let shard = state.join("soak-store/shard-1");
    let watermark = state.join("soak-store/watermark");
    fs::remove_file(&shard).unwrap();
    let held = fs::read(&watermark).unwrap();
    let error = volume_session(&mut lock, "vol-0a").unwrap_err();
    assert!(error.contains("holds its mark"), "{error}");
    assert_eq!(fs::read(&watermark).unwrap(), held);
    assert!(!shard.exists());

    let mut corrupt = held.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    fs::write(&watermark, &corrupt).unwrap();
    let error = volume_session(&mut lock, "vol-0a").unwrap_err();
    assert_eq!(error, format!("soak watermark: invalid data; {RESTORE}"));
    assert_eq!(fs::read(&watermark).unwrap(), corrupt);
    assert!(!shard.exists());
    drop(lock);
    remove(&state);
}

/// A lookup of the user the log runs as that fails at the opener's seed arm refuses the open. With the shard
/// record absent the opener loads the log ahead of the client's open, and it seeds an empty watermark where
/// that load finds no log. A lookup that fails `ENOENT` there, over a watermark that holds the shard's mark,
/// reads as no lost log: the open refuses with the lookup's error and names no restore, the watermark keeps
/// its bytes and its file, and no shard record appears. With the lookup passing, the next open refuses the
/// store for the mark.
#[test]
fn a_failed_lookup_of_the_log_s_user_at_the_seed_arm_refuses_the_open_and_seeds_nothing() {
    use crate::storage::store::OWNER_ERRNO;

    let state = state("seed-lookup");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let shard = state.join("soak-store/shard-1");
    let watermark = state.join("soak-store/watermark");
    fs::remove_file(&shard).unwrap();
    let file = || fs::metadata(&watermark).unwrap().ino();
    let held = (fs::read(&watermark).unwrap(), file());
    OWNER_ERRNO.set(Some(libc::ENOENT));
    let refused = volume_session(&mut lock, "vol-0a").unwrap_err();
    assert_eq!(OWNER_ERRNO.take(), None, "the seed arm ran the lookup");
    // The refusal carries the lookup's own error, as the operating system words the scripted errno.
    let lookup = std::io::Error::from_raw_os_error(libc::ENOENT).to_string();
    assert!(
        refused.starts_with("soak watermark: ")
            && refused.contains(&lookup)
            && !refused.contains(RESTORE),
        "{refused}"
    );
    let stands = (fs::read(&watermark).unwrap(), file());
    assert!(stands == held, "the watermark keeps its bytes and its file");
    assert!(!shard.exists(), "no shard record appears");
    let marked = volume_session(&mut lock, "vol-0a").unwrap_err();
    assert!(marked.contains("holds its mark"), "{marked}");
    drop(lock);
    remove(&state);
}

/// The refusal of the run after the first one, whose stored shard record `rewrite` replaced, asserting that the
/// refusal left the record's bytes.
fn refusal_after_rewrite(name: &str, rewrite: impl FnOnce(&[u8]) -> Vec<u8>) -> String {
    let state = state(name);
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    rewrite_shard(&lock, rewrite);
    let shard = state.join("soak-store/shard-1");
    let held = fs::read(&shard).unwrap();
    let error = volume_session(&mut lock, "vol-0a").unwrap_err();
    assert_eq!(fs::read(&shard).unwrap(), held);
    drop(lock);
    remove(&state);
    error
}

pub(in crate::soak) fn rewrite_shard(lock: &OwnerLock, rewrite: impl FnOnce(&[u8]) -> Vec<u8>) {
    let (dir, owner) = store_dir(lock).unwrap();
    let mut store = LocalStore::over(dir, owner).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let item = store.read(&key).unwrap().unwrap();
    assert_eq!(
        store.write(
            &key,
            &Write::Exact {
                expect: item.version,
                value: rewrite(&item.value),
            },
        ),
        Outcome::Committed(item.version.next().unwrap())
    );
}

/// The codec rejects a current-format shard record when its owner field (`36..44`) contains only zero bytes.
fn zero_owner(value: &[u8]) -> Vec<u8> {
    let mut damaged = value.to_vec();
    damaged[36..44].fill(0);
    damaged
}

/// A shard record naming another host as owner refuses before the bump: the error names the owner and the restore
/// step, and the record keeps its bytes.
#[test]
fn a_shard_record_of_another_owner_refuses_without_a_bump() {
    let error = refusal_after_rewrite("foreign", |value| {
        let mut record = ShardRecord::decode(value).unwrap();
        record.owner = Host::new(HOST + 1).unwrap();
        record
            .encoded(&Key::Shard(Shard::new(SHARD).unwrap()))
            .unwrap()
    });
    assert!(error.contains("owner"), "{error}");
    assert!(error.contains(RESTORE), "{error}");
}

#[test]
fn a_shard_record_at_its_last_attempt_or_generation_refuses_at_the_open_and_keeps_its_bytes() {
    use crate::failover::records::ATTEMPTS_MAX;
    use crate::net::ownership::ShardGeneration;
    type Spent = fn(ShardRecord) -> ShardRecord;
    let rows: [(&str, Spent, Result<(), &str>); 3] = [
        (
            "exhausted-attempts",
            |record| ShardRecord {
                attempts: ATTEMPTS_MAX,
                ..record
            },
            Err("soak store: AttemptsExhausted"),
        ),
        (
            "exhausted-generation",
            |record| ShardRecord {
                generation: ShardGeneration::new(u64::from(u32::MAX)).unwrap(),
                ..record
            },
            Err("soak store: GenerationExhausted"),
        ),
        (
            "one-attempt-left",
            |record| ShardRecord {
                attempts: ATTEMPTS_MAX - 1,
                ..record
            },
            Ok(()),
        ),
    ];
    for (name, spent, expected) in rows {
        let state = state(name);
        let mut lock = lock(&state);
        volume_session(&mut lock, "vol-0a").unwrap();
        let key = Key::Shard(Shard::new(SHARD).unwrap());
        rewrite_shard(&lock, |value| {
            spent(ShardRecord::decode(value).unwrap())
                .encoded(&key)
                .unwrap()
        });
        let shard = state.join("soak-store/shard-1");
        let held = fs::read(&shard).unwrap();
        let (dir, owner) = store_dir(&lock).unwrap();
        let volume = VolumeId::new("vol-0a").unwrap();
        let opened = open_typed(dir, owner, &volume, (Reach::Shared, true))
            .map(drop)
            .map_err(Unopened::text);
        assert_eq!(
            opened,
            expected.map_err(str::to_owned),
            "{name}: the open refuses a record whose next bump has no value, and no other"
        );
        assert_eq!(fs::read(&shard).unwrap(), held, "{name}");
        drop(lock);
        remove(&state);
    }
}

/// For `Reach::Instance` and `Reach::Attached`, the session refuses the decodable shard record before the bump,
/// reports the reach and the format step, and the record keeps its bytes.
#[test]
fn a_single_reach_shard_record_refuses_without_a_bump() {
    for (name, reach) in [("instance", Reach::Instance), ("attached", Reach::Attached)] {
        let error = refusal_after_rewrite(name, |value| {
            let record = ShardRecord {
                reach,
                ..ShardRecord::decode(value).unwrap()
            };
            let encoded = record
                .encoded(&Key::Shard(Shard::new(SHARD).unwrap()))
                .unwrap();
            assert_eq!(ShardRecord::decode(&encoded).unwrap().reach, reach);
            encoded
        });
        assert!(error.contains(&format!("{reach:?} reach")), "{error}");
        assert!(error.contains(FORMAT), "{error}");
    }
}

#[test]
fn a_lab_owner_s_client_opens_over_a_single_reach_mapping_where_the_acceptance_serves_its_kind_alone()
 {
    use crate::bind::DeviceKind;
    use crate::storage::device::assume_supplies;
    let volume = crate::bind::serial_of("vol-0a").unwrap();
    let rows = [
        (
            DeviceKind::Nvme,
            0xcd01,
            Reach::Instance,
            "AWS1F2E3D4C5B6A7980",
        ),
        (DeviceKind::Hdd, 0x8061, Reach::Attached, volume.as_str()),
    ];
    for (kind, device, reach, serial) in rows {
        let other = match kind {
            DeviceKind::Nvme => DeviceKind::Hdd,
            _ => DeviceKind::Nvme,
        };
        let state = state(&format!("lab-owner-{kind}"));
        let nvme = crate::soak::bound_tests::binding(kind, device, serial);
        let mappings = Mappings {
            nvme: Some(nvme.clone()),
            ..crate::bind::mappings_tests::sample(None)
        };
        mappings.write(&state.join("mappings")).unwrap();
        let mut lock = lock(&state);
        let refused = Err(format!(
            "the mappings record kind {kind} on reach {reach:?}, which this build's device acceptance does not serve: SingleReachCheck::Unsupplied"
        ));
        assert_eq!(
            owner_client(&mut lock, &nvme, 0).map(drop),
            refused,
            "{kind}"
        );
        let beside = assume_supplies(other);
        assert_eq!(
            owner_client(&mut lock, &nvme, 0).map(drop),
            refused,
            "{kind} beside {other}"
        );
        drop(beside);
        assert!(
            !state.join(STORE_DIR).exists(),
            "{kind}: no store directory"
        );
        let _assumed = assume_supplies(kind);
        open(&mut lock, &nvme).expect("the soak's first run creates the record");
        let (_, mut client, (shard, ..)) = owner_client(&mut lock, &nvme, 0).unwrap();
        let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
        assert_eq!(read.value().reach, reach, "{kind}");
        drop(client);
        drop(lock);
        fs::remove_file(state.join("mappings")).unwrap();
        remove(&state);
    }
}

/// A shard record in the version-1 layout, the same fields with `beat` in place of the cut, namespace and
/// ancestry, refuses the run with the conditional format step before any write, and the record keeps its bytes.
#[test]
fn a_shard_record_of_the_previous_format_refuses_with_the_format_step() {
    let error = refusal_after_rewrite("format", |value| {
        let mut v1 = value[..100].to_vec();
        v1[4..6].copy_from_slice(&1u16.to_be_bytes());
        v1.extend(0u64.to_be_bytes());
        v1.extend(&value[108..114]);
        assert_eq!(v1.len(), 114);
        v1
    });
    assert!(error.contains("(Length)"), "{error}");
    assert!(
        error.contains("if another format version wrote the record, run the binary that wrote it"),
        "{error}"
    );
    assert!(
        !error.contains("the record is of another format version"),
        "{error}"
    );
}

/// A current-format shard record with a zero owner refuses the run with the codec error it fails and the conditional
/// format step, which claims no format mismatch, before any write, and the record keeps its bytes.
#[test]
fn a_damaged_current_format_shard_record_refuses_with_its_codec_error() {
    let error = refusal_after_rewrite("damaged", zero_owner);
    assert!(error.contains("(Field)"), "{error}");
    assert!(
        error.contains("otherwise bind a replacement volume into a new state directory"),
        "{error}"
    );
    assert!(
        !error.contains("the record is of another format version"),
        "{error}"
    );
}

/// A shard record rolled back to an earlier run's bytes falls below the watermark, so the run refuses and the
/// record keeps the rolled-back bytes.
#[test]
fn a_rolled_back_shard_record_refuses() {
    let state = state("rolled");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let shard = state.join("soak-store/shard-1");
    let earlier = fs::read(&shard).unwrap();
    volume_session(&mut lock, "vol-0a").unwrap();
    fs::write(&shard, &earlier).unwrap();
    let error = volume_session(&mut lock, "vol-0a").unwrap_err();
    assert_eq!(
        error,
        format!(
            "soak store: shard 1 fell below or reused the mark its watermark holds \
             (Regression(Value(Shard(Shard(1))))); {RESTORE}"
        )
    );
    assert_eq!(fs::read(&shard).unwrap(), earlier);
    let (dir, owner) = store_dir(&lock).unwrap();
    let volume = VolumeId::new("vol-0a").unwrap();
    assert!(
        matches!(
            open_typed(dir, owner, &volume, (Reach::Shared, false)),
            Err(Unopened::Other(_))
        ),
        "a regressed record keeps the class of a refused store result"
    );
    assert_eq!(fs::read(&shard).unwrap(), earlier);
    drop(lock);
    remove(&state);
}

fn store_files(state: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fs::read_dir(state.join(STORE_DIR))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect()
}

fn restore_store(state: &Path, copy: &[(PathBuf, Vec<u8>)]) {
    use std::io::Write as _;
    let store = state.join(STORE_DIR);
    for (path, _) in store_files(state) {
        fs::remove_file(path).unwrap();
    }
    fs::remove_dir(&store).unwrap();
    DirBuilder::new().mode(0o700).create(&store).unwrap();
    for (path, bytes) in copy {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .unwrap();
        file.write_all(bytes).unwrap();
    }
}

fn run_over(
    media: &crate::storage::device::sim::Media,
    session: Session,
    unread: bool,
) -> (
    Option<crate::soak::SoakFailure>,
    crate::storage::MetadataOutcome,
    usize,
) {
    use crate::storage::owner_fixture::{self, Fault, TestPlatform};
    use crate::storage::{DeviceStatus, MetadataOutcome};
    let config = crate::soak::SoakConfig {
        seed: 0x5EED,
        keys: std::num::NonZeroU8::new(16).unwrap(),
        body_cap: 40_000,
        capacity: 8,
        pressure: 2,
        cut_every: 8,
        patience: Duration::from_secs(10),
    };
    let storage = owner_fixture::heap_storage_on(512 << 10, 64 << 10);
    let arena = owner_fixture::arena_on(TestPlatform::heap(4096), 16, 8);
    let device = crate::storage::device::sim::SimConfig {
        max_transfer: 16384,
        ..crate::storage::volume_fixture::config_for(7)
    };
    let facts = crate::storage::volume_fixture::facts_for(device.capacity, device.max_transfer);
    let (disk, control) =
        crate::storage::device::sim::sim_attached(device, std::rc::Rc::clone(media), facts);
    let volume = crate::storage::Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture_under(session),
        owner_fixture::DEPTH,
        owner_fixture::TICK,
        &mut crate::storage::EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let reader = storage.register().unwrap();
    let mut soak = crate::soak::Soak::new(&storage, volume, reader, config, Vec::new());
    soak.device = Some(control.clone());
    let mut failed = !unread;
    for _ in 0..400 {
        if !failed && let Some(&slot_a) = owner_fixture::read_tokens(&control).first() {
            control.fault(slot_a, Fault::Status(DeviceStatus::Kernel(-5)));
            failed = true;
        }
        let _ = soak.step();
        if soak.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
    }
    assert!(failed, "the run read root slot A");
    (
        soak.failure(),
        soak.metadata_outcome(),
        owner_fixture::writes(&control),
    )
}

#[test]
fn a_run_an_unread_root_slot_ended_is_told_to_start_no_run_since_the_next_run_of_a_store_one_attempt_behind_rewrites_both_roots()
 {
    use crate::soak::SoakFailure;
    use crate::storage::{MetadataOutcome, Slot};
    const ROOTS: std::ops::Range<usize> = 0..8192;
    let state = state("one-attempt-behind");
    let mut lock = lock(&state);
    let media = crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA);
    let first = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!(
        run_over(&media, first, false).1,
        MetadataOutcome::Open,
        "premise: the first run formats the volume"
    );
    let behind = store_files(&state);
    let last = volume_session(&mut lock, "vol-0a").unwrap();
    let roots = last.get();
    assert_eq!(
        run_over(&media, last, false).1,
        MetadataOutcome::Open,
        "premise: the volume's last run opens it under its session"
    );
    let held = media.borrow()[ROOTS].to_vec();

    restore_store(&state, &behind);
    let compared = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!(
        compared.get(),
        roots,
        "the restored store issues the session of the volume's roots a second time"
    );
    let stale = SoakFailure::Metadata {
        outcome: MetadataOutcome::StaleSession,
    };
    assert_eq!(
        run_over(&media, compared, false),
        (Some(stale), MetadataOutcome::StaleSession, 0),
        "over two roots it read, the run compares them with its session and refuses"
    );
    restore_store(&state, &behind);
    let refused = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!(refused.get(), roots);
    let unread = SoakFailure::Metadata {
        outcome: MetadataOutcome::SlotUnreadable { slot: Slot::A },
    };
    assert_eq!(
        run_over(&media, refused, true),
        (
            Some(unread),
            MetadataOutcome::SlotUnreadable { slot: Slot::A },
            0
        ),
        "a failed read of slot A ends the same run ahead of that comparison"
    );
    assert!(media.borrow()[ROOTS] == held[..], "and it writes no root");

    let blank = SoakFailure::Metadata {
        outcome: MetadataOutcome::BlankDevice,
    };
    for (failure, reach) in [
        (unread, Reach::Shared),
        (unread, Reach::Instance),
        (unread, Reach::Attached),
        (blank, Reach::Instance),
        (blank, Reach::Attached),
    ] {
        let act = failure.remedy(reach);
        for run in ["run the soak", "run again", "once more", "second run"] {
            assert!(
                !act.contains(run),
                "{failure:?} under {reach:?} compared no root with its session, so its act names no run: {act}"
            );
        }
    }
    assert!(
        unread.remedy(Reach::Shared).contains("start no run"),
        "the act of an unread slot says so"
    );

    let next = volume_session(&mut lock, "vol-0a").unwrap();
    assert!(next.get() > roots);
    let (failure, outcome, writes) = run_over(&media, next, false);
    assert_eq!(
        (failure, outcome),
        (None, MetadataOutcome::Open),
        "the run behind the refused one passes the comparison under the restored store"
    );
    assert!(writes >= 2, "it wrote its RESET roots");
    let now = media.borrow()[ROOTS].to_vec();
    assert!(
        now[..4096] != held[..4096] && now[4096..] != held[4096..],
        "and both root slots hold other bytes than the volume's last run left"
    );
    drop(lock);
    remove(&state);
}

/// A FIFO, a symbolic link or an oversized file at the shard record's path refuses the run, the FIFO without
/// blocking, and a store directory open to its group or replaced by a symbolic link refuses.
#[test]
fn records_and_directories_other_than_private_files_refuse() {
    let state = state("entries");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let shard = state.join("soak-store/shard-1");
    let held = fs::read(&shard).unwrap();
    fs::remove_file(&shard).unwrap();
    let fifo = std::ffi::CString::new(shard.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let shared = format!(
        "soak store: the record file shard-1 is not a regular file of this user with mode 0600; {PRIVATE_RECORD}"
    );
    assert_eq!(
        volume_session(&mut lock, "vol-0a").map(|session| session.get()),
        Err(shared.clone()),
        "a FIFO record"
    );
    fs::remove_file(&shard).unwrap();
    let elsewhere = state.join("elsewhere");
    fs::write(&elsewhere, &held).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &shard).unwrap();
    assert!(
        volume_session(&mut lock, "vol-0a").is_err(),
        "a linked record"
    );
    fs::remove_file(&shard).unwrap();
    let past = SECOND as usize + SLOT_HEAD + ITEM_LIMIT + 1;
    let mut long = held.clone();
    long.resize(past, 0);
    Mappings::write_bytes(&shard, &long).unwrap();
    assert_eq!(
        volume_session(&mut lock, "vol-0a").map(|session| session.get()),
        Err(format!(
            "soak store: the record file shard-1 holds {past} bytes, more than the {} of a record file; {RESTORE}",
            past - 1
        )),
        "a record file with a whole slot, longer than two slots"
    );
    Mappings::write_bytes(&shard, &vec![0; SECOND as usize + SLOT_HEAD]).unwrap();
    assert_eq!(
        volume_session(&mut lock, "vol-0a").map(|session| session.get()),
        Err(format!("soak store: invalid data; {UNREAD_RECORD}")),
        "a zeroed record"
    );
    Mappings::write_bytes(&shard, &held).unwrap();
    fs::set_permissions(&shard, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        volume_session(&mut lock, "vol-0a").map(|session| session.get()),
        Err(shared),
        "a record of another mode"
    );
    fs::set_permissions(&shard, fs::Permissions::from_mode(0o600)).unwrap();
    volume_session(&mut lock, "vol-0a").unwrap();

    let store = state.join("soak-store");
    fs::set_permissions(&store, fs::Permissions::from_mode(0o750)).unwrap();
    let error = volume_session(&mut lock, "vol-0a").unwrap_err();
    assert_eq!(
        error,
        format!(
            "soak store: {} is not a private directory of this user; {PRIVATE_STORE}",
            store.display()
        )
    );
    fs::set_permissions(&store, fs::Permissions::from_mode(0o700)).unwrap();
    let moved = state.join("moved");
    fs::rename(&store, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &store).unwrap();
    let error = volume_session(&mut lock, "vol-0a").unwrap_err();
    assert!(error.contains("private directory"), "{error}");
    fs::remove_file(&store).unwrap();
    fs::rename(&moved, &store).unwrap();
    drop(lock);
    remove(&state);
}

#[test]
fn local_store_writes_commit_only_on_their_condition() {
    let state = state("writes");
    let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let path = store.path(&key);
    let create = |value: &[u8]| Write::Create(value.to_vec());
    let exact = |expect: Version, value: &[u8]| Write::Exact {
        expect,
        value: value.to_vec(),
    };
    assert_eq!(
        store.write(&key, &exact(Version::FIRST, b"a")),
        Outcome::NotCommitted(Refusal::Condition)
    );
    assert!(!path.exists());
    assert_eq!(
        store.write(&key, &create(b"a")),
        Outcome::Committed(Version::FIRST)
    );
    let first = fs::read(&path).unwrap();
    assert_eq!(
        store.write(&key, &create(b"b")),
        Outcome::NotCommitted(Refusal::Condition)
    );
    let second = Version::FIRST.next().unwrap();
    assert_eq!(
        store.write(&key, &exact(second, b"b")),
        Outcome::NotCommitted(Refusal::Condition)
    );
    assert_eq!(fs::read(&path).unwrap(), first);
    assert_eq!(
        store.write(&key, &exact(Version::FIRST, &vec![0; ITEM_LIMIT + 1])),
        Outcome::NotCommitted(Refusal::Rejected)
    );
    assert_eq!(fs::read(&path).unwrap(), first);
    assert_eq!(
        store.write(&key, &exact(Version::FIRST, b"b")),
        Outcome::Committed(second)
    );
    assert_eq!(
        store.read(&key),
        Ok(Some(Item {
            version: second,
            value: b"b".to_vec()
        }))
    );

    let other = Key::Shard(Shard::new(SHARD + 1).unwrap());
    let staging = state.join("shard-2.tmp");
    fs::create_dir(&staging).unwrap();
    assert_eq!(store.write(&other, &create(b"c")), Outcome::Unknown);
    fs::remove_dir(&staging).unwrap();
    assert!(!store.path(&other).exists());

    fs::write(&path, [0; 7]).unwrap();
    assert_eq!(store.read(&key), Err(Unavailable));
    assert_eq!(
        [
            store.write(&key, &exact(second, b"c")),
            store.write(&key, &exact(second, &vec![0; ITEM_LIMIT + 1]))
        ],
        [Refusal::Unsent, Refusal::Rejected].map(Outcome::NotCommitted),
        "over a record whose slots hold no item: a write of an admitted value, and a write past the item limit"
    );
    assert_eq!(fs::read(&path).unwrap(), [0; 7]);
    remove(&state);
}

/// A state directory whose parent the group can write fails the owner lock's private-directory check, and the run
/// refuses before it creates the store directory.
#[test]
fn a_state_directory_under_a_shared_parent_refuses_before_the_store() {
    let parent = state("shared");
    let state = parent.join("state");
    DirBuilder::new().mode(0o700).create(&state).unwrap();
    let mut lock = lock(&state);
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o770)).unwrap();
    let error = volume_session(&mut lock, "vol-0a").unwrap_err();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(error.contains("state directory"), "{error}");
    assert!(!state.join(STORE_DIR).exists());
    drop(lock);
    remove(&state);
    fs::remove_dir(&parent).unwrap();
}

#[test]
fn a_volume_id_that_does_not_parse_refuses_before_the_store_directory_is_created() {
    let state = state("volume-id");
    let mut lock = lock(&state);
    let store = |state: &Path| {
        fs::symlink_metadata(state.join(STORE_DIR))
            .map(|meta| meta.is_dir())
            .map_err(|error| error.kind())
    };
    let mut wrong = Vec::new();
    for volume in ["", "vol-", "vol-0G", "vol0a", "vol-0123456789abcdef01"] {
        let refused = volume_session(&mut lock, volume).map(|session| session.get());
        let left = store(&state);
        if refused != Err("soak store: the mappings' volume ID".to_owned())
            || left != Err(io::ErrorKind::NotFound)
        {
            wrong.push(format!(
                "{volume:?}: {refused:?}, the store path reads {left:?}"
            ));
        }
    }
    let first = volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get());
    let made = store(&state);
    drop(lock);
    remove(&state);
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!((first, made), (Ok(2), Ok(true)));
}

#[test]
fn a_record_and_a_watermark_of_another_mode_are_refusals_of_the_store_s_own_records() {
    let state = state("shared-class");
    let mut held = lock(&state);
    volume_session(&mut held, "vol-0a").unwrap();
    let volume = VolumeId::new("vol-0a").unwrap();
    for (name, act) in [
        ("shard-1", PRIVATE_RECORD),
        ("watermark", PRIVATE_WATERMARK),
    ] {
        let path = state.join("soak-store").join(name);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let (dir, owner) = store_dir(&held).unwrap();
        let refused = open_typed(dir, owner, &volume, (Reach::Shared, false)).err();
        let Some(Unopened::Records(text)) = refused else {
            panic!("{name}: the refusal is of another class");
        };
        assert!(text.ends_with(act), "{name}: {text}");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    drop(held);
    remove(&state);
}

/// A record with a special bit beside mode 0600 is no file the store wrote as it stands. Over a store that a
/// first session made, with a sticky, a set-group-ID or a set-user-ID bit on `shard-1`, the store's load of
/// the shard's key refuses `InvalidData`, and the open refuses as a refusal of the store's own records, in a
/// text that names the file and ends in the step for a record of another mode. The file keeps its bytes, its
/// inode and its mode: an open whose first read lays a copy at the record's name changes the inode, also
/// where a later check refuses. With the bit cleared the open passes. The record is put in the process's
/// effective group first, so that the change of mode keeps the set-group-ID bit whatever group the store
/// directory hands down; the mode is set last and read back.
#[test]
fn a_record_with_a_special_bit_is_refused_by_the_store_s_load_and_by_the_open_and_keeps_its_file() {
    let state = state("special-bit");
    let mut held = lock(&state);
    volume_session(&mut held, "vol-0a").unwrap();
    let volume = VolumeId::new("vol-0a").unwrap();
    let path = state.join(STORE_DIR).join("shard-1");
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let set = |mode: u32| {
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        fs::metadata(&path).unwrap().mode() & 0o7777
    };
    let opened = |held: &Held| {
        let (dir, owner) = store_dir(held).unwrap();
        match open_typed(dir, owner, &volume, (Reach::Shared, false)) {
            Err(Unopened::Records(text)) => ("records", text),
            Err(Unopened::Other(text)) => ("other", text),
            Ok(_) => ("opened", String::new()),
        }
    };
    for bit in [0o1000, 0o2000, 0o4000] {
        crate::storage::store::in_own_group(&path);
        assert_eq!(
            set(0o600 | bit),
            0o600 | bit,
            "premise: the bit {bit:o} is set"
        );
        let stood = (fs::read(&path).unwrap(), fs::metadata(&path).unwrap().ino());
        let (dir, owner) = store_dir(&held).unwrap();
        let loaded = LocalStore::over(dir, owner).unwrap().load(&key);
        let loaded = loaded.map(|item| item.is_some());
        let (class, text) = opened(&held);
        let meta = fs::metadata(&path).unwrap();
        let left = (
            fs::read(&path).unwrap() == stood.0,
            meta.ino() == stood.1,
            format!("{:o}", meta.mode() & 0o7777),
        );
        assert_eq!(
            (
                loaded.map_err(|error| error.kind()),
                class,
                text.contains("shard-1"),
                text.ends_with(PRIVATE_RECORD),
                left
            ),
            (
                Err(io::ErrorKind::InvalidData),
                "records",
                true,
                true,
                (true, true, format!("{:o}", 0o600 | bit))
            ),
            "{bit:o}: the store's load, the open's class, whether its text names the record and ends in the \
             record's step, and whether the file keeps its bytes and its inode, with its mode in octal: {text}"
        );
        assert_eq!(set(0o600), 0o600);
        assert_eq!(opened(&held).0, "opened", "{bit:o}: the open at mode 0600");
    }
    drop(held);
    remove(&state);
}

/// The store refuses the run when the watermark path holds a FIFO, a symbolic link, or a file exceeding the load
/// limit. The FIFO open returns without blocking, and the shard record keeps its bytes.
#[test]
fn a_fifo_link_or_oversized_watermark_refuses() {
    let state = state("watermark");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let watermark = state.join("soak-store/watermark");
    let shard = state.join("soak-store/shard-1");
    let held = (fs::read(&watermark).unwrap(), fs::read(&shard).unwrap());
    fs::remove_file(&watermark).unwrap();
    let fifo = std::ffi::CString::new(watermark.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert_eq!(
        volume_session(&mut lock, "vol-0a").map(|session| session.get()),
        Err(format!("soak watermark: invalid data; {RESTORE}")),
        "a FIFO watermark"
    );
    fs::remove_file(&watermark).unwrap();
    let elsewhere = state.join("elsewhere");
    fs::write(&elsewhere, &held.0).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &watermark).unwrap();
    assert_eq!(
        volume_session(&mut lock, "vol-0a").map(|session| session.get()),
        Err("soak watermark: Too many levels of symbolic links (os error 40)".to_owned()),
        "a linked watermark"
    );
    fs::remove_file(&watermark).unwrap();
    let oversized = fs::File::create(&watermark).unwrap();
    oversized
        .set_len(crate::storage::store::LOAD_LIMIT + 1)
        .unwrap();
    oversized
        .set_permissions(fs::Permissions::from_mode(0o600))
        .unwrap();
    drop(oversized);
    assert_eq!(
        volume_session(&mut lock, "vol-0a").map(|session| session.get()),
        Err(format!("soak watermark: invalid data; {RESTORE}")),
        "an oversized watermark"
    );
    Mappings::write_bytes(&watermark, &held.0).unwrap();
    fs::set_permissions(&watermark, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        volume_session(&mut lock, "vol-0a").map(|session| session.get()),
        Err(format!(
            "soak watermark: the watermark file is not a regular file of this user with mode 0600; {PRIVATE_WATERMARK}"
        )),
        "a watermark of another mode"
    );
    fs::set_permissions(&watermark, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(fs::read(&shard).unwrap(), held.1);
    assert_eq!(
        volume_session(&mut lock, "vol-0a").unwrap().epoch().get(),
        4
    );
    drop(lock);
    remove(&state);
}

/// With shard 1 absent, `volume_session` refuses a watermark of mode 0644 with `PRIVATE_WATERMARK`. With the
/// watermark at mode 0600 again, it refuses the absent shard record whose mark the watermark holds.
#[test]
fn a_watermark_of_another_mode_beside_no_shard_record_refuses_with_the_watermark_s_act() {
    let state = state("watermark-first");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let watermark = state.join("soak-store/watermark");
    fs::remove_file(state.join("soak-store/shard-1")).unwrap();
    fs::set_permissions(&watermark, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        volume_session(&mut lock, "vol-0a").map(|session| session.get()),
        Err(format!(
            "soak watermark: the watermark file is not a regular file of this user with mode 0600; {PRIVATE_WATERMARK}"
        )),
        "a watermark of another mode beside no shard record"
    );
    fs::set_permissions(&watermark, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        volume_session(&mut lock, "vol-0a").map(|session| session.get()),
        Err(format!(
            "soak store: shard 1 is absent while the watermark holds its mark; {RESTORE}"
        )),
        "the watermark's act, applied, leaves the lost shard record's refusal"
    );
    drop(lock);
    remove(&state);
}

/// A record of exactly the item limit loads from either slot, so a file of two full slots loads, and a slot naming
/// one byte more holds no item, so a file holding only that slot is unavailable.
#[test]
fn a_record_loads_up_to_the_item_limit() {
    let state = state("limit");
    let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let full = |version: Version| Item {
        version,
        value: vec![7; ITEM_LIMIT],
    };
    let second = Version::FIRST.next().unwrap();
    assert_eq!(
        store.write(&key, &Write::Create(vec![7; ITEM_LIMIT])),
        Outcome::Committed(Version::FIRST)
    );
    assert_eq!(store.read(&key), Ok(Some(full(Version::FIRST))));
    assert_eq!(
        store.write(
            &key,
            &Write::Exact {
                expect: Version::FIRST,
                value: vec![7; ITEM_LIMIT]
            }
        ),
        Outcome::Committed(second)
    );
    let path = store.path(&key);
    assert_eq!(
        fs::metadata(&path).unwrap().len(),
        SECOND + (SLOT_HEAD + ITEM_LIMIT) as u64
    );
    assert_eq!(store.read(&key), Ok(Some(full(second))));
    let past = Item {
        version: Version::FIRST,
        value: vec![7; ITEM_LIMIT + 1],
    };
    Mappings::write_bytes(&path, &slot(0, &past)).unwrap();
    assert_eq!(store.read(&key), Err(Unavailable));
    remove(&state);
}

/// An exact-version write overwrites the slot that does not hold the record, in the same file, so a slot the next
/// write tears or corrupts leaves the record the other slot holds: the file loads the record before that write, and
/// the next write commits over the damaged slot. A file whose slots hold no item is unavailable.
#[test]
fn an_overwrite_leaves_the_other_slot_intact() {
    let state = state("slots");
    let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let path = store.path(&key);
    let item = |version: u64, value: &[u8]| Item {
        version: Version::new(version).unwrap(),
        value: value.to_vec(),
    };
    let exact = |expect: u64, value: &[u8]| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: value.to_vec(),
    };
    assert_eq!(
        store.write(&key, &Write::Create(b"a".to_vec())),
        Outcome::Committed(Version::FIRST)
    );
    let inode = fs::metadata(&path).unwrap().ino();
    for (version, value) in [(2, b"b"), (3, b"c")] {
        assert_eq!(
            store.write(&key, &exact(version - 1, value)),
            Outcome::Committed(Version::new(version).unwrap())
        );
        assert_eq!(store.read(&key), Ok(Some(item(version, value))));
    }
    assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
    let bytes = fs::read(&path).unwrap();
    let second = SECOND as usize;
    assert_eq!(&bytes[..SLOT_HEAD + 1], slot(0, &item(3, b"c")));
    assert_eq!(&bytes[second..], slot(SECOND, &item(2, b"b")));

    let mut torn = bytes.clone();
    torn[SLOT_HEAD] ^= 1;
    fs::write(&path, &torn).unwrap();
    assert_eq!(store.read(&key), Ok(Some(item(2, b"b"))));
    assert_eq!(
        store.write(&key, &exact(2, b"d")),
        Outcome::Committed(Version::new(3).unwrap())
    );
    assert_eq!(store.read(&key), Ok(Some(item(3, b"d"))));

    let mut moved = fs::read(&path).unwrap();
    let first = moved[..SLOT_HEAD + 1].to_vec();
    moved[second..].copy_from_slice(&first);
    moved[..SLOT_HEAD + 1].fill(0);
    fs::write(&path, &moved).unwrap();
    assert_eq!(
        store.read(&key),
        Err(Unavailable),
        "a slot copied to the other offset fails its digest"
    );
    remove(&state);
}

/// An exact write at the last version refuses as rejected and leaves the record's bytes.
#[test]
fn an_exact_write_at_the_last_version_refuses() {
    let state = state("last-version");
    let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let last = Version::new(u64::MAX).unwrap();
    let bytes = slot(
        0,
        &Item {
            version: last,
            value: vec![1],
        },
    );
    Mappings::write_bytes(&store.path(&key), &bytes).unwrap();
    assert_eq!(
        store.write(
            &key,
            &Write::Exact {
                expect: last,
                value: vec![2]
            }
        ),
        Outcome::NotCommitted(Refusal::Rejected)
    );
    assert_eq!(fs::read(store.path(&key)).unwrap(), bytes);
    remove(&state);
}

/// A slot overwrite changes the bytes under every hard link of the record's file, so the store admits a record
/// with one link alone.
#[test]
fn a_record_with_a_second_hard_link_refuses_and_both_names_keep_their_bytes() {
    let state = state("second-name");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let (record, second) = (state.join("soak-store/shard-1"), state.join("second-name"));
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let mut store =
        LocalStore::over(HeldDir::open(&state.join(STORE_DIR)).unwrap(), owner()).unwrap();
    let item = store.read(&key).unwrap().expect("the shard record");
    ShardRecord::decode(&item.value).expect("a valid shard record");
    let exact = Write::Exact {
        expect: item.version,
        value: item.value,
    };
    let held = fs::read(&record).unwrap();
    fs::hard_link(&record, &second).unwrap();
    let written = store.write(&key, &exact);
    let created = store.write(&key, &Write::Create(b"c".to_vec()));
    let read = store.read(&key);
    drop(store);
    let run = volume_session(&mut lock, "vol-0a").map(|session| session.get());
    let linked = "soak store: the record file shard-1 has more than one hard link; remove its other names, \
                  which `find -samefile` lists on its mount, and run again";
    assert_eq!(
        (written, created, read, run),
        (
            Outcome::NotCommitted(Refusal::Denied),
            Outcome::NotCommitted(Refusal::Denied),
            Err(Unavailable),
            Err(linked.to_owned())
        ),
        "a record under two names: the exact-version write, the create, the read and the run"
    );
    assert_eq!(
        (fs::read(&record).unwrap(), fs::read(&second).unwrap()),
        (held.clone(), held.clone()),
        "the bytes under the record's name and under the second name"
    );
    fs::remove_file(&second).unwrap();
    let mut store =
        LocalStore::over(HeldDir::open(&state.join(STORE_DIR)).unwrap(), owner()).unwrap();
    assert_eq!(
        store.write(&key, &exact),
        Outcome::Committed(item.version.next().unwrap()),
        "control: the same write commits over the record under one name"
    );
    drop(store);
    assert_ne!(fs::read(&record).unwrap(), held);
    let run = volume_session(&mut lock, "vol-0a").map(|session| session.get());
    assert!(
        run.is_ok(),
        "control: the record under one name admits a run: {run:?}"
    );
    fs::write(&record, b"no record\n").unwrap();
    assert_eq!(
        volume_session(&mut lock, "vol-0a").map(|session| session.get()),
        Err(format!("soak store: invalid data; {UNREAD_RECORD}")),
        "control: a record under one name whose slots hold no item"
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_record_whose_last_name_goes_behind_the_write_s_name_pin_refuses_the_write_ahead_of_its_slot() {
    let mut seen = Vec::new();
    for look in [false, true] {
        let state = state(&format!("unlinked-late-{look}"));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let key = Key::Shard(Shard::new(SHARD).unwrap());
        let record = state.join("shard-1");
        assert_eq!(
            store.write(&key, &Write::Create(b"a".to_vec())),
            Outcome::Committed(Version::FIRST)
        );
        let opened = fs::File::open(&record).unwrap();
        let exact = Write::Exact {
            expect: Version::FIRST,
            value: b"b".to_vec(),
        };
        let name = record.clone();
        let unlink = move || fs::remove_file(&name).unwrap();
        match look {
            true => LOADED.set(Some(Box::new(move || {
                crate::bind::PINNED.set(Some(Box::new(unlink)));
            }))),
            false => crate::bind::PINNED.set(Some(Box::new(unlink))),
        }
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let steps = std::rc::Rc::clone(&heard);
        SLOT_STEPS.set(Some(Box::new(move |_, step| {
            steps.borrow_mut().push(step);
            Ok(())
        })));
        let written = store.write(&key, &exact);
        drop(SLOT_STEPS.take());
        let ran = LOADED.take().is_none() && crate::bind::PINNED.take().is_none();
        let links = opened.metadata().unwrap().nlink();
        drop(store);
        remove(&state);
        seen.push((look, ran, links, written, heard.take()));
    }
    let denied = Outcome::NotCommitted(Refusal::Denied);
    assert_eq!(
        seen,
        [
            (false, true, 0, denied, vec![]),
            (true, true, 0, denied, vec![SlotStep::Sync]),
        ],
        "(whether the pin is the look's ahead of the slot write, or the open's; the unlink ran behind that \
         pin; the open file's links; the write; the slot steps heard)"
    );
}

#[test]
fn each_store_act_names_the_owner_and_the_mode_its_check_holds() {
    let replace = "restore the soak store that last attached this volume, or bind a replacement volume into a new \
                   state directory";
    assert_eq!(RESTORE, replace);
    assert_eq!(
        PRIVATE_RECORD,
        format!(
            "where the file is this store's own record, give it this user and mode 0600 (`chown` and `chmod 600`) \
             and run again; otherwise {replace}"
        )
    );
    assert_eq!(
        PRIVATE_WATERMARK,
        format!(
            "where the file is this store's own watermark, give it this user and mode 0600 (`chown` and `chmod \
             600`) and run again; otherwise {replace}"
        )
    );
    assert_eq!(
        PRIVATE_STORE,
        format!(
            "where the directory is this volume's soak store, give it this user and mode 0700 (`chown` and `chmod \
             700`) and run again; a symbolic link or another file at that name is no store: {replace}"
        )
    );
    assert_eq!(
        UNREAD_RECORD,
        format!(
            "a record file whose slots hold no whole record, as a record cut short or zeroed is, does not come \
             back by a further run: {replace}"
        )
    );
}

#[test]
fn a_name_linked_after_a_write_s_open_refuses_the_write_ahead_of_its_slot() {
    let state = state("linked-late");
    let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let (record, second) = (state.join("shard-1"), state.join("second-name"));
    assert_eq!(
        store.write(&key, &Write::Create(b"a".to_vec())),
        Outcome::Committed(Version::FIRST)
    );
    let held = fs::read(&record).unwrap();
    let exact = Write::Exact {
        expect: Version::FIRST,
        value: b"b".to_vec(),
    };
    let (from, to) = (record.clone(), second.clone());
    LOADED.set(Some(Box::new(move || fs::hard_link(&from, &to).unwrap())));
    let written = store.write(&key, &exact);
    assert!(
        LOADED.take().is_none(),
        "premise: the write loaded the record"
    );
    assert_eq!(written, Outcome::NotCommitted(Refusal::Denied));
    assert_eq!(
        (fs::read(&record).unwrap(), fs::read(&second).unwrap()),
        (held.clone(), held.clone()),
        "the bytes under the record's name and under the second name"
    );
    fs::remove_file(&second).unwrap();
    assert_eq!(
        store.write(&key, &exact),
        Outcome::Committed(Version::FIRST.next().unwrap()),
        "control: the same write commits over the record under one name"
    );
    assert_ne!(fs::read(&record).unwrap(), held);
    remove(&state);
}

#[test]
fn a_record_file_renamed_or_replaced_after_a_write_s_open_refuses_the_write_ahead_of_its_slot() {
    use std::io::Read as _;

    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let other = Key::Shard(Shard::new(SHARD + 1).unwrap());
    let exact = Write::Exact {
        expect: Version::FIRST,
        value: b"b".to_vec(),
    };
    let mut seen = Vec::new();
    for case in [
        "renamed aside",
        "linked and replaced",
        "replaced",
        "linked twice and replaced",
        "control",
    ] {
        let state = state(&format!("displaced-{}", case.replace(' ', "-")));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let [record, replacement, first, second] =
            ["shard-1", "shard-2", "first-name", "second-name"].map(|name| state.join(name));
        for (key, value) in [(&key, b"a"), (&other, b"r")] {
            assert_eq!(
                store.write(key, &Write::Create(value.to_vec())),
                Outcome::Committed(Version::FIRST),
                "{case}: premise: the record and the replacement"
            );
        }
        let held = fs::read(&record).unwrap();
        let replacing = fs::read(&replacement).unwrap();
        let mut opened = fs::File::open(&record).unwrap();
        let (from, to) = (record.clone(), replacement.clone());
        let (one, two) = (first.clone(), second.clone());
        let change: Box<dyn FnOnce()> = match case {
            "renamed aside" => Box::new(move || fs::rename(&from, &one).unwrap()),
            "linked and replaced" => Box::new(move || {
                fs::hard_link(&from, &one).unwrap();
                fs::rename(&to, &from).unwrap();
            }),
            "replaced" => Box::new(move || fs::rename(&to, &from).unwrap()),
            "linked twice and replaced" => Box::new(move || {
                fs::hard_link(&from, &one).unwrap();
                fs::hard_link(&from, &two).unwrap();
                fs::rename(&to, &from).unwrap();
            }),
            _ => Box::new(|| ()),
        };
        LOADED.set(Some(change));
        let written = store.write(&key, &exact);
        assert!(
            LOADED.take().is_none(),
            "{case}: premise: the write loaded the record"
        );
        let mut opened_bytes = Vec::new();
        opened.read_to_end(&mut opened_bytes).unwrap();
        let links = opened.metadata().unwrap().nlink();
        let names = [&record, &first, &second].map(|name| {
            fs::read(name).ok().map(|bytes| match bytes {
                bytes if bytes == held => "the record's bytes",
                bytes if bytes == replacing => "the replacement's bytes",
                _ => "other bytes",
            })
        });
        seen.push((case, written, opened_bytes == held, links, names));
        remove(&state);
    }
    let denied = Outcome::NotCommitted(Refusal::Denied);
    let (kept, replaced) = (Some("the record's bytes"), Some("the replacement's bytes"));
    assert_eq!(
        seen,
        [
            ("renamed aside", denied, true, 1, [None, kept, None]),
            (
                "linked and replaced",
                denied,
                true,
                1,
                [replaced, kept, None]
            ),
            ("replaced", denied, true, 0, [replaced, None, None]),
            (
                "linked twice and replaced",
                denied,
                true,
                2,
                [replaced, kept, kept]
            ),
            (
                "control",
                Outcome::Committed(Version::FIRST.next().unwrap()),
                false,
                1,
                [Some("other bytes"), None, None]
            ),
        ],
        "each case: the write, whether the file the write opened keeps the record's bytes, that file's link \
         count, and the bytes under the record's name and under the two other names"
    );
}

#[test]
fn a_name_linked_or_replaced_after_a_read_s_open_refuses_the_read_ahead_of_its_renewal() {
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let other = Key::Shard(Shard::new(SHARD + 1).unwrap());
    let sync = SlotStep::Sync;
    let mut seen = Vec::new();
    for case in [
        "linked",
        "renamed aside",
        "linked and replaced",
        "failed renewal",
        "control",
    ] {
        let state = state(&format!("read-displaced-{}", case.replace(' ', "-")));
        let mut writer = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        for (key, value) in [(&key, b"a"), (&other, b"r")] {
            assert_eq!(
                writer.write(key, &Write::Create(value.to_vec())),
                Outcome::Committed(Version::FIRST),
                "{case}: premise: the record and the replacement"
            );
        }
        let second = Write::Exact {
            expect: Version::FIRST,
            value: b"a".to_vec(),
        };
        assert_eq!(
            writer.write(&key, &second),
            Outcome::Committed(Version::FIRST.next().unwrap()),
            "{case}: premise: a record above its first version"
        );
        drop(writer);
        let [record, replacement, aside] =
            ["shard-1", "shard-2", "aside"].map(|name| state.join(name));
        let (from, to, by) = (record.clone(), aside.clone(), replacement.clone());
        let mut change: Option<Box<dyn FnOnce()>> = Some(match case {
            "linked" => Box::new(move || fs::hard_link(&from, &to).unwrap()),
            "renamed aside" => Box::new(move || fs::rename(&from, &to).unwrap()),
            "linked and replaced" => Box::new(move || {
                fs::hard_link(&from, &to).unwrap();
                fs::rename(&by, &from).unwrap();
            }),
            _ => Box::new(|| ()),
        });
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let steps = std::rc::Rc::clone(&heard);
        let fault = [(RecordStep::Write, Scripted::Errno(libc::EIO))];
        let fault = &fault[..usize::from(case == "failed renewal")];
        let stood = fs::metadata(&record).unwrap().ino();
        SLOT_STEPS.set(Some(Box::new(move |_, step| {
            if let Some(change) = change.take() {
                change();
            }
            steps.borrow_mut().push(step);
            Ok(())
        })));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let text = |item: Item| String::from_utf8(item.value).unwrap();
        let (first, _) = scripted_run(fault, |_| {}, || store.read(&key));
        let first = (first.map(|item| item.map(text)), heard.take());
        match case {
            "linked" => fs::remove_file(&aside).unwrap(),
            "renamed aside" | "linked and replaced" => fs::rename(&aside, &record).unwrap(),
            _ => {}
        }
        let kept = fs::metadata(&record).unwrap().ino() == stood;
        let second = (store.read(&key).map(|item| item.map(text)), heard.take());
        drop(SLOT_STEPS.take());
        seen.push((case, first, kept, second));
        remove(&state);
    }
    let held = || Ok(Some("a".to_owned()));
    let settled = || (held(), vec![sync]);
    let refused = |case| (case, (Err(Unavailable), vec![sync]), true, settled());
    assert_eq!(
        seen,
        [
            refused("linked"),
            refused("renamed aside"),
            refused("linked and replaced"),
            refused("failed renewal"),
            ("control", settled(), false, settled()),
        ],
        "a store's first read of a record whose name changes inside the read's first data sync, or whose \
         renewal fails, with its slot steps; whether the record's own file stands behind it; and the next read \
         under the restored name with its slot steps"
    );
}

/// `second` drops a successfully constructed `LocalStore` before returning `None`.
pub(in crate::soak) fn second(state: &Path) -> Option<(io::ErrorKind, String)> {
    let refused = LocalStore::over(HeldDir::open(state).unwrap(), owner()).err();
    refused.map(|error| (error.kind(), error.to_string()))
}

pub(in crate::soak) fn taken(state: &Path) -> Option<(io::ErrorKind, String)> {
    let named = fs::canonicalize(state).unwrap();
    let text = format!(
        "the store directory {} is locked by another store value, and one store value writes a store directory \
         at a time",
        named.display()
    );
    Some((io::ErrorKind::WouldBlock, text))
}

#[test]
fn a_second_store_value_over_a_directory_is_refused_while_the_first_lives() {
    let state = state("one-value");
    let moved = state.with_extension("moved");
    let held = HeldDir::open(&state).unwrap();
    let over = |dir: HeldDir| {
        let refused = LocalStore::over(dir, owner()).err();
        refused.map(|error| (error.kind(), error.to_string()))
    };
    let first = LocalStore::over(held.clone(), owner()).unwrap();
    let beside = [
        (second(&state), taken(&state)),
        (over(held.clone()), taken(&state)),
    ];
    fs::rename(&state, &moved).unwrap();
    let renamed = (second(&moved), taken(&moved));
    fs::rename(&moved, &state).unwrap();
    let kept = first._locked.0.try_clone().unwrap();
    drop(first);
    let behind = [second(&state), over(held)];
    drop(kept);
    remove(&state);
    let [(other_open, wanted), (same_hold, _)] = beside;
    assert_eq!(
        (other_open, same_hold, renamed.0, behind),
        (wanted.clone(), wanted, renamed.1, [None, None]),
        "a second store value over the directory, while the first lives: through another open, through a clone \
         of the first value's hold, and under the directory's new name; and behind the first value's drop, \
         through an open and through the hold, while a duplicate of the lock's descriptor stays open, so \
         the drop's own release frees the lock"
    );
}

#[test]
fn a_store_value_in_another_process_is_refused_while_this_process_holds_the_directory() {
    use crate::exact_child::{self, ExactChild, Outcome as Ended};
    const ID: &str = "soak::store::tests::a_store_value_in_another_process_is_refused_while_this_process_holds_the_directory";
    const HELD: &str = "KESTRIKE_SOAK_STORE_HELD";
    if exact_child::is_child(ID) {
        exact_child::report(&exact_child::entered(ID));
        let state = PathBuf::from(std::env::var_os(HELD).expect("the parent names the directory"));
        let built = match second(&state) {
            None => "built",
            refused if refused == taken(&state) => "refused",
            Some(_) => "failed",
        };
        exact_child::report(built);
        return;
    }
    let state = state("one-value-two-processes");
    let env = [(HELD, state.as_os_str())];
    let child = || {
        let spawned = ExactChild::spawn(ID, &env).unwrap();
        match spawned.finish(Instant::now() + Duration::from_secs(60)) {
            Ended::Completed { reports } => reports,
            ended => panic!("the child ended {ended:?}"),
        }
    };
    let first = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let beside = child();
    let kept = first._locked.0.try_clone().unwrap();
    drop(first);
    let behind = child();
    drop(kept);
    remove(&state);
    let reports = |built: &str| vec![exact_child::entered(ID), built.to_owned()];
    assert_eq!(
        (beside, behind),
        (reports("refused"), reports("built")),
        "the child's construction over the directory while this process holds a store value over it, and \
         behind that value's drop, while this process keeps a duplicate of the lock's descriptor open"
    );
}

#[test]
fn a_settling_read_admits_no_second_store_value_at_any_of_its_steps() {
    let state = state("paused-read");
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let two = Item {
        version: Version::FIRST.next().unwrap(),
        value: b"two".to_vec(),
    };
    let exact = Write::Exact {
        expect: Version::FIRST,
        value: two.value.clone(),
    };
    let mut writer = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    assert_eq!(
        [
            writer.write(&key, &Write::Create(b"one".to_vec())),
            writer.write(&key, &exact)
        ],
        [Version::FIRST, two.version].map(Outcome::Committed),
        "premise: the record stands at version 2"
    );
    drop(writer);
    let mut reader = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let paused = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let pause = || {
        let (noted, held) = (std::rc::Rc::clone(&paused), state.clone());
        move |step: String| noted.borrow_mut().push((step, second(&held)))
    };
    let (slots, records) = (pause(), pause());
    SLOT_STEPS.set(Some(Box::new(move |_, step| {
        slots(format!("{step:?}"));
        Ok(())
    })));
    let observe = move |step| records(format!("{step:?}"));
    let (read, _) = scripted_run(&[], observe, || reader.read(&key));
    drop(SLOT_STEPS.take());
    let record = failed_sync::record_of(&File::open(state.join("shard-1")).unwrap());
    let refused = taken(&state);
    drop(reader);
    let behind = second(&state);
    remove(&state);
    let steps = [
        "Sync",
        "Create",
        "Write",
        "FileSync",
        "Link",
        "Exchange",
        "Probe",
        "Unlink",
        "DirectoryOpen",
        "DirectorySync",
    ];
    assert_eq!(
        (paused.take(), read, record, behind),
        (
            steps
                .map(|step| (step.to_owned(), refused.clone()))
                .to_vec(),
            Ok(Some(two.clone())),
            Some(two),
            None
        ),
        "each slot step and record step of a settling read with the second construction made at it, the read, \
         the record the file holds behind it, and a construction behind the reader's drop"
    );
}

#[test]
fn a_settled_read_admits_no_second_store_value_inside_its_slot_selection() {
    let state = state("paused-settled-read");
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let two = Item {
        version: Version::FIRST.next().unwrap(),
        value: b"two".to_vec(),
    };
    let exact = Write::Exact {
        expect: Version::FIRST,
        value: two.value.clone(),
    };
    let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    assert_eq!(
        [
            store.write(&key, &Write::Create(b"one".to_vec())),
            store.write(&key, &exact)
        ],
        [Version::FIRST, two.version].map(Outcome::Committed),
        "premise: the store keeps version 2 settled in the second slot"
    );
    let selecting = std::rc::Rc::new(std::cell::Cell::new(None));
    let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (noted, held) = (std::rc::Rc::clone(&selecting), state.clone());
    HEADED.set(Some((
        SECOND,
        Box::new(move || noted.set(Some(second(&held)))),
    )));
    let steps = std::rc::Rc::clone(&heard);
    SLOT_STEPS.set(Some(Box::new(move |_, step| {
        steps.borrow_mut().push(step);
        Ok(())
    })));
    let read = store.read(&key);
    drop(SLOT_STEPS.take());
    let refused = taken(&state);
    drop(store);
    remove(&state);
    assert_eq!(
        (selecting.take(), read, heard.take()),
        (Some(refused), Ok(Some(two)), vec![SlotStep::Sync]),
        "the second construction made while a read of a settled key stands between the head and the value of \
         the record's current slot, the read, and its slot steps"
    );
}

#[test]
fn an_exact_write_admits_no_second_store_value_behind_its_slot_selection() {
    let state = state("paused-write");
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let two = Item {
        version: Version::FIRST.next().unwrap(),
        value: b"two".to_vec(),
    };
    let exact = Write::Exact {
        expect: Version::FIRST,
        value: two.value.clone(),
    };
    let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    assert_eq!(
        store.write(&key, &Write::Create(b"one".to_vec())),
        Outcome::Committed(Version::FIRST),
        "premise: the record stands at version 1"
    );
    let selected = std::rc::Rc::new(std::cell::Cell::new(None));
    let paused = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (loaded, held) = (std::rc::Rc::clone(&selected), state.clone());
    LOADED.set(Some(Box::new(move || loaded.set(Some(second(&held))))));
    let (noted, held) = (std::rc::Rc::clone(&paused), state.clone());
    SLOT_STEPS.set(Some(Box::new(move |_, step| {
        noted.borrow_mut().push((step, second(&held)));
        Ok(())
    })));
    let written = store.write(&key, &exact);
    drop(SLOT_STEPS.take());
    let record = failed_sync::record_of(&File::open(state.join("shard-1")).unwrap());
    let refused = taken(&state);
    drop(store);
    let behind = second(&state);
    remove(&state);
    let wrote = SlotStep::Write {
        at: SECOND,
        len: SLOT_HEAD + 3,
    };
    assert_eq!(
        (selected.take(), paused.take(), written, record, behind),
        (
            Some(refused.clone()),
            [SlotStep::Sync, wrote, SlotStep::Sync]
                .map(|step| (step, refused.clone()))
                .to_vec(),
            Outcome::Committed(two.version),
            Some(two),
            None
        ),
        "the second construction made behind an exact write's slot selection, each slot step of the write with \
         the second construction made at it, the write, the record the file holds behind it, and a \
         construction behind the store's drop"
    );
}

#[test]
fn a_create_leaves_a_record_that_took_its_name_behind_the_write_s_open() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let state = state("create-taken");
    let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let other = Key::Shard(Shard::new(SHARD + 1).unwrap());
    assert_eq!(
        store.write(&other, &Write::Create(b"theirs".to_vec())),
        Outcome::Committed(Version::FIRST),
        "premise: another record, which the case moves to the created record's name"
    );
    let (record, theirs) = (state.join("shard-1"), state.join("shard-2"));
    let standing = |path: &Path| {
        let meta = fs::metadata(path).unwrap();
        (meta.ino(), fs::read(path).unwrap())
    };
    let taken = standing(&theirs);
    let (from, to, mut once) = (theirs.clone(), record.clone(), true);
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step == RecordStep::Rename && std::mem::take(&mut once) {
                fs::rename(&from, &to).unwrap();
            }
        }),
    }));
    let written = store.write(&key, &Write::Create(b"ours".to_vec()));
    drop(SCRIPT.take());
    let kept = standing(&record) == taken;
    let third = Key::Shard(Shard::new(SHARD + 2).unwrap());
    let (unsynced, _) = scripted_run(
        &[(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))],
        |_| {},
        || store.write(&third, &Write::Create(b"third".to_vec())),
    );
    let text = |item: Item| String::from_utf8(item.value).unwrap();
    let read = store.read(&key).map(|item| item.map(text));
    let names = names(&state);
    drop(store);
    remove(&state);
    assert_eq!(
        (written, kept, unsynced, read, names),
        (
            Outcome::NotCommitted(Refusal::Condition),
            true,
            Outcome::Unknown,
            Ok(Some("theirs".to_owned())),
            vec!["shard-1".to_owned()]
        ),
        "(the create; whether the entry that took the name keeps its inode and bytes; another key's create \
         whose directory sync fails, which refuses every key that waits for a sync; a read of the key; the \
         directory's names)"
    );
}

#[test]
fn a_create_whose_directory_open_fails_keeps_its_name_and_the_pending_key_for_the_next_sync() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let pending = Key::Shard(Shard::new(SHARD + 1).unwrap());
    let mut seen = Vec::new();
    for (case, failed, errno) in [
        ("open", RecordStep::DirectoryOpen, libc::EMFILE),
        ("sync", RecordStep::DirectorySync, libc::EIO),
    ] {
        let state = state(&format!("create-failed-{case}"));
        let staged = state.join(format!("shard-2{}", crate::bind::STAGING_SUFFIX));
        let (record, mut renames) = (state.join("shard-2"), true);
        SCRIPT.set(Some(Script {
            outcomes: vec![
                (RecordStep::Rename, Scripted::Errno(libc::EIO)),
                (failed, Scripted::Errno(errno)),
            ],
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Rename && std::mem::take(&mut renames) {
                    fs::rename(&staged, &record).unwrap();
                }
            }),
        }));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let cut = store.write(&pending, &Write::Create(b"two".to_vec()));
        let ahead =
            SCRIPT.with_borrow(|script| script.as_ref().map_or(0, |script| script.reached.len()));
        let made = store.write(&key, &Write::Create(b"one".to_vec()));
        let reached = || SCRIPT.with_borrow(|script| script.as_ref().unwrap().reached.clone());
        let own: Vec<RecordStep> = (reached()[ahead..].iter())
            .map(|(step, _)| *step)
            .filter(|step| {
                matches!(
                    step,
                    RecordStep::Rename
                        | RecordStep::DirectoryOpen
                        | RecordStep::DirectorySync
                        | RecordStep::Unlink
                )
            })
            .collect();
        let standing = names(&state);
        let text = |item: Item| String::from_utf8(item.value).unwrap();
        let reads = [key, pending].map(|key| {
            let ahead = reached().len();
            let read = store.read(&key).map(|item| item.map(text));
            let syncs = |step: &&(RecordStep, _)| step.0 == RecordStep::DirectorySync;
            (read, reached()[ahead..].iter().filter(syncs).count())
        });
        let script = SCRIPT.take().expect("the script this case set");
        seen.push((
            case,
            [cut, made],
            own,
            standing,
            reads,
            script.outcomes.len(),
        ));
        drop(store);
        remove(&state);
    }
    let [renamed, opened, synced, unlinked] = [
        RecordStep::Rename,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
        RecordStep::Unlink,
    ];
    let record = |value: &str| Ok(Some(value.to_owned()));
    assert_eq!(
        seen,
        [
            (
                "open",
                [Outcome::Unknown; 2],
                vec![renamed, opened],
                vec!["shard-1".to_owned(), "shard-2".to_owned()],
                [(record("one"), 1), (record("two"), 0)],
                0
            ),
            (
                "sync",
                [Outcome::Unknown; 2],
                vec![renamed, opened, synced, unlinked],
                vec!["shard-2".to_owned()],
                [(Err(Unavailable), 0), (Err(Unavailable), 0)],
                0
            ),
        ],
        "(the directory step that fails in the create; the pending key's cut create and the create; the \
         create's own record steps; the names behind it; a read of the created key and then of the pending \
         key, each with the directory syncs it reached; the scripted outcomes unreached)"
    );
}

#[test]
fn a_passed_directory_sync_clears_every_pending_key_and_a_create_that_published_nothing_leaves_none()
 {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

    let key = |shard: u32| Key::Shard(Shard::new(shard).unwrap());
    let failed = Scripted::Errno(libc::EIO);
    let text = |item: Item| String::from_utf8(item.value).unwrap();
    let mut seen = Vec::new();
    for (case, ended, passing) in [
        ("create", RecordStep::Rename, true),
        ("renewal", RecordStep::Rename, true),
        ("file-sync", RecordStep::FileSync, false),
    ] {
        let state = state(&format!("pending-{case}"));
        let one = Write::Create(b"one".to_vec());
        if case == "renewal" {
            let mut earlier = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
            assert_eq!(
                earlier.write(&key(2), &one),
                Outcome::Committed(Version::FIRST),
                "premise: an earlier store value's record, which the store value under test renews"
            );
        }
        let staged = state.join(format!("shard-1{}", crate::bind::STAGING_SUFFIX));
        let (record, mut renames) = (state.join("shard-1"), ended == RecordStep::Rename);
        let passed = passing.then_some((RecordStep::DirectorySync, Scripted::Pass));
        let outcomes = [Some((ended, failed)), passed]
            .into_iter()
            .flatten()
            .chain([(RecordStep::DirectorySync, failed)])
            .collect();
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Rename && std::mem::take(&mut renames) {
                    fs::rename(&staged, &record).unwrap();
                }
            }),
        }));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let mut made = vec![format!("{:?}", store.write(&key(1), &one))];
        match case {
            "create" => made.push(format!("{:?}", store.write(&key(2), &one))),
            "renewal" => made.push(format!(
                "{:?}",
                store.read(&key(2)).map(|item| item.map(text))
            )),
            _ => {}
        }
        made.push(format!("{:?}", store.write(&key(3), &one)));
        let syncs = || {
            SCRIPT.with_borrow(|script| {
                let reached = &script.as_ref().unwrap().reached;
                let sync = |step: &&(RecordStep, _)| step.0 == RecordStep::DirectorySync;
                reached.iter().filter(sync).count()
            })
        };
        let ahead = syncs();
        let read = store.read(&key(1)).map(|item| item.map(text));
        let behind = syncs() - ahead;
        let script = SCRIPT.take().unwrap();
        seen.push((case, made, read, behind, script.outcomes.len()));
        drop(store);
        remove(&state);
    }
    let made = |between: &[&str]| {
        let calls = [&["Unknown"], between, &["Unknown"]].concat();
        Vec::from_iter(calls.into_iter().map(str::to_owned))
    };
    assert_eq!(
        seen,
        [
            (
                "create",
                made(&["Committed(Version(1))"]),
                Ok(Some("one".to_owned())),
                0,
                0
            ),
            (
                "renewal",
                made(&["Ok(Some(\"one\"))"]),
                Ok(Some("one".to_owned())),
                0,
                0
            ),
            ("file-sync", made(&[]), Ok(None), 0, 0),
        ],
        "(the call whose directory sync passes, or the step shard 1's create ends at with no entry made; the \
         create of shard 1, which ends with an error behind a rename that took effect in the first two rows, \
         then the create of shard 2 or the first read of an earlier store value's shard 2, then the create \
         of shard 3, whose directory sync fails; a read of shard 1; the directory syncs that read reached; \
         the scripted outcomes unreached)"
    );
}

#[test]
fn a_create_whose_directory_sync_failed_leaves_a_file_that_took_its_name_behind_the_look() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let mut seen = Vec::new();
    for copied in [true, false] {
        let state = state(&format!("create-replaced-{copied}"));
        let (record, aside) = (state.join("shard-1"), state.join("aside"));
        let changed = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (name, copy, put) = (record.clone(), aside.clone(), std::rc::Rc::clone(&changed));
        SCRIPT.set(Some(Script {
            outcomes: vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))],
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step != RecordStep::DirectorySync || put.borrow().is_some() {
                    return;
                }
                let mut bytes = fs::read(&name).unwrap();
                match copied {
                    true => {
                        fs::copy(&name, &copy).unwrap();
                        fs::rename(&copy, &name).unwrap();
                    }
                    false => {
                        *bytes.last_mut().unwrap() ^= 1;
                        fs::write(&name, &bytes).unwrap();
                    }
                }
                *put.borrow_mut() = Some((fs::metadata(&name).unwrap().ino(), bytes));
            }),
        }));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let made = store.write(&key, &Write::Create(b"one".to_vec()));
        let script = SCRIPT.take().expect("the script this case set");
        let unlinks = (script.reached.iter())
            .filter(|(step, _)| *step == RecordStep::Unlink)
            .count();
        let standing = fs::metadata(&record).ok().map(|meta| meta.ino());
        let standing = standing.zip(fs::read(&record).ok());
        let read = store.read(&key).map(|item| item.map(|item| item.value));
        drop(store);
        remove(&state);
        let changed = changed.take();
        let stands = changed.is_some() && standing == changed;
        seen.push((copied, made, stands, unlinks, read));
    }
    assert_eq!(
        seen,
        [
            (true, Outcome::Unknown, true, 0, Err(Unavailable)),
            (false, Outcome::Unknown, true, 0, Err(Unavailable)),
        ],
        "(whether, at the failing sync, a copy of the record took its name, or the published file's last \
         byte changed in place; the create; whether the file of that change stands at the name with its \
         bytes; the unlink steps reached; a read of the key)"
    );
}

/// `EMFILE` models process descriptor exhaustion. When `DirectoryOpen` fails, the key stays in `unnamed` and the
/// next read syncs the directory.
#[test]
fn a_directory_open_that_fails_ahead_of_the_sync_leaves_the_key_for_the_next_sync() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let mut seen = Vec::new();
    for (case, failed) in [
        ("open", RecordStep::DirectoryOpen),
        ("sync", RecordStep::DirectorySync),
    ] {
        let state = state(&format!("unnamed-failed-{case}"));
        let staged = state.join(format!("shard-1{}", crate::bind::STAGING_SUFFIX));
        let (record, mut renames) = (state.join("shard-1"), true);
        SCRIPT.set(Some(Script {
            outcomes: vec![
                (RecordStep::Rename, Scripted::Errno(libc::EIO)),
                (failed, Scripted::Errno(libc::EMFILE)),
            ],
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Rename && std::mem::take(&mut renames) {
                    fs::rename(&staged, &record).unwrap();
                }
            }),
        }));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let made = store.write(&key, &Write::Create(b"one".to_vec()));
        let text = |item: Item| String::from_utf8(item.value).unwrap();
        let reads = [(); 2].map(|()| store.read(&key).map(|item| item.map(text)));
        let script = SCRIPT.take().expect("the script this case set");
        let syncs = (script.reached.iter())
            .filter(|(step, _)| *step == RecordStep::DirectorySync)
            .count();
        seen.push((case, made, reads, syncs, script.outcomes.len()));
        drop(store);
        remove(&state);
    }
    let one = Ok(Some("one".to_owned()));
    assert_eq!(
        seen,
        [
            ("open", Outcome::Unknown, [Err(Unavailable), one], 1, 0),
            (
                "sync",
                Outcome::Unknown,
                [Err(Unavailable), Err(Unavailable)],
                1,
                0
            ),
        ],
        "(the step that fails behind a create cut at its rename; the create; two reads; the directory syncs \
         reached; the scripted outcomes unreached)"
    );
}

#[test]
fn a_failed_directory_sync_refuses_its_key_for_the_store_s_life_and_a_create_cut_ahead_of_its_sync_takes_one()
 {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Step {
        Slot(SlotStep),
        Directory(RecordStep),
    }
    #[derive(Clone, Copy)]
    enum Call {
        Read,
        Exact(u64, &'static str),
        Create,
        Long,
    }
    #[derive(Clone, Copy, PartialEq)]
    enum Created {
        /// The create's own directory sync fails.
        Unsynced,
        /// The rename takes effect and reports an error, so the create ends ahead of its directory sync.
        Renamed,
        Committed,
    }
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let (read, two) = (Call::Read, Call::Exact(1, "two"));
    let mut seen = Vec::new();
    for (case, created, later, calls) in [
        (
            "failed sync",
            Created::Unsynced,
            0,
            [read, two, Call::Create, read],
        ),
        (
            "failed sync, long",
            Created::Unsynced,
            0,
            [Call::Long, read, two, Call::Long],
        ),
        ("cut, read", Created::Renamed, 0, [read, read, two, read]),
        (
            "cut, write",
            Created::Renamed,
            0,
            [two, Call::Exact(2, "six"), read, read],
        ),
        (
            "cut, failed read",
            Created::Renamed,
            1,
            [read, read, two, Call::Create],
        ),
        (
            "cut, failed write",
            Created::Renamed,
            1,
            [two, two, read, Call::Create],
        ),
        ("control", Created::Committed, 0, [read, two, read, read]),
    ] {
        let state = state(&format!("unnamed-{}", case.replace([',', ' '], "-")));
        let fault = sync_fault(&state);
        let trace = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (slots, records) = (std::rc::Rc::clone(&trace), std::rc::Rc::clone(&trace));
        SLOT_STEPS.set(Some(Box::new(move |_, step| {
            slots.borrow_mut().push(Step::Slot(step));
            Ok(())
        })));
        let mut outcomes = match created {
            Created::Unsynced => vec![(RecordStep::DirectorySync, fault)],
            Created::Renamed => vec![(RecordStep::Rename, Scripted::Errno(libc::EIO))],
            Created::Committed => Vec::new(),
        };
        outcomes.extend(vec![(RecordStep::DirectorySync, fault); later]);
        let staged = state.join(format!("shard-1{}", crate::bind::STAGING_SUFFIX));
        let (record, mut renames) = (state.join("shard-1"), created == Created::Renamed);
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Rename && std::mem::take(&mut renames) {
                    fs::rename(&staged, &record).unwrap();
                }
                if matches!(
                    step,
                    RecordStep::Rename | RecordStep::DirectoryOpen | RecordStep::DirectorySync
                ) {
                    records.borrow_mut().push(Step::Directory(step));
                }
            }),
        }));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let create = Write::Create(b"one".to_vec());
        let made = store.write(&key, &create);
        let mut taken = vec![(format!("{made:?}"), trace.take())];
        for call in calls {
            let outcome = match call {
                Call::Read => {
                    let text = |item: Item| String::from_utf8(item.value).unwrap();
                    format!("{:?}", store.read(&key).map(|item| item.map(text)))
                }
                Call::Exact(expect, text) => {
                    let write = Write::Exact {
                        expect: Version::new(expect).unwrap(),
                        value: text.as_bytes().to_vec(),
                    };
                    format!("{:?}", store.write(&key, &write))
                }
                Call::Create => format!("{:?}", store.write(&key, &create)),
                Call::Long => {
                    let write = Write::Exact {
                        expect: Version::FIRST,
                        value: vec![0; ITEM_LIMIT + 1],
                    };
                    format!("{:?}", store.write(&key, &write))
                }
            };
            taken.push((outcome, trace.take()));
        }
        drop(SLOT_STEPS.take());
        let script = SCRIPT.take().expect("the script this case set");
        let faulted = (RecordStep::DirectorySync, Some(fault));
        let faulted = script.reached.iter().filter(|step| **step == faulted);
        let scripted = format!(
            "directory syncs failed: {}, scripted outcomes unreached: {}",
            faulted.count(),
            script.outcomes.len()
        );
        taken.push((scripted, Vec::new()));
        seen.push((case, taken));
        drop(store);
        remove(&state);
    }
    let sync = Step::Slot(SlotStep::Sync);
    let wrote = |at| {
        Step::Slot(SlotStep::Write {
            at,
            len: SLOT_HEAD + 3,
        })
    };
    let [renamed, opened, synced] = [
        RecordStep::Rename,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ]
    .map(Step::Directory);
    let text = |outcome: &str| outcome.to_owned();
    let scripted = |failed: u8| {
        let counts = format!("directory syncs failed: {failed}, scripted outcomes unreached: 0");
        (counts, Vec::new())
    };
    let unknown = || (text("Unknown"), vec![renamed]);
    let unavailable = || (text("Err(Unavailable)"), Vec::new());
    let unsent = || (text("NotCommitted(Unsent)"), Vec::new());
    let got = |value: &str, steps: Vec<Step>| (format!("Ok(Some({value:?}))"), steps);
    let settling = vec![sync, wrote(0), sync, opened, synced];
    assert_eq!(
        seen,
        [
            (
                "failed sync",
                vec![
                    (text("Unknown"), vec![renamed, opened, synced]),
                    unavailable(),
                    unsent(),
                    unsent(),
                    unavailable(),
                    scripted(1),
                ]
            ),
            (
                "failed sync, long",
                vec![
                    (text("Unknown"), vec![renamed, opened, synced]),
                    unsent(),
                    unavailable(),
                    unsent(),
                    unsent(),
                    scripted(1),
                ]
            ),
            (
                "cut, read",
                vec![
                    unknown(),
                    got("one", settling.clone()),
                    got("one", vec![sync]),
                    (
                        text("Committed(Version(2))"),
                        vec![sync, wrote(SECOND), sync]
                    ),
                    got("two", vec![sync]),
                    scripted(0),
                ]
            ),
            (
                "cut, write",
                vec![
                    unknown(),
                    (
                        text("Committed(Version(2))"),
                        vec![sync, wrote(0), sync, opened, synced, wrote(SECOND), sync]
                    ),
                    (text("Committed(Version(3))"), vec![sync, wrote(0), sync]),
                    got("six", vec![sync]),
                    got("six", vec![sync]),
                    scripted(0),
                ]
            ),
            (
                "cut, failed read",
                vec![
                    unknown(),
                    (text("Err(Unavailable)"), settling.clone()),
                    unavailable(),
                    unsent(),
                    unsent(),
                    scripted(1),
                ]
            ),
            (
                "cut, failed write",
                vec![
                    unknown(),
                    (text("NotCommitted(Unsent)"), settling),
                    unsent(),
                    unavailable(),
                    unsent(),
                    scripted(1),
                ]
            ),
            (
                "control",
                vec![
                    (text("Committed(Version(1))"), vec![renamed, opened, synced]),
                    got("one", vec![sync]),
                    (
                        text("Committed(Version(2))"),
                        vec![sync, wrote(SECOND), sync]
                    ),
                    got("two", vec![sync]),
                    got("two", vec![sync]),
                    scripted(0),
                ]
            ),
        ],
        "each call through one store with its slot steps and its rename, directory open and directory sync, in \
         order. The store directory's sync fails once where a case scripts it and passes at every later call. \
         Behind a create whose own directory sync failed, every call is refused with no step, a write of a \
         value past the item limit included, which answers unsent as every other write to the key does. Behind a create \
         whose rename took effect and reported an error, the first read or exact write syncs the directory once; \
         where that sync fails, every later call is refused with no step. Each list ends with the count of \
         syncs of the store directory that failed and of scripted outcomes its calls left unreached"
    );
}

#[test]
fn a_failed_directory_sync_refuses_every_key_whose_create_ended_ahead_of_its_sync() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

    #[derive(Clone, Copy)]
    enum Call {
        Create(u32, &'static str),
        Read(u32),
        Exact(u32),
    }
    let key = |shard: u32| Key::Shard(Shard::new(shard).unwrap());
    let create = |shard, text| Call::Create(shard, text);
    let created = [create(1, "one"), create(2, "two")];
    let third = create(3, "three");
    let exacts = [Call::Exact(1), Call::Exact(2)];
    let mut seen = Vec::new();
    for (case, cut, calls) in [
        (
            "read",
            2,
            [
                &created[..],
                &[Call::Read(1), third, Call::Read(2)],
                &exacts,
            ]
            .concat(),
        ),
        (
            "create",
            1,
            [&created[..], &[third, Call::Read(1)], &exacts].concat(),
        ),
    ] {
        let state = state(&format!("unnamed-keys-{case}"));
        let fault = sync_fault(&state);
        let mut outcomes = vec![(RecordStep::Rename, Scripted::Errno(libc::EIO)); cut];
        outcomes.push((RecordStep::DirectorySync, fault));
        let staged = |shard: usize| {
            let name = format!("shard-{shard}");
            let staging = format!("{name}{}", crate::bind::STAGING_SUFFIX);
            (state.join(staging), state.join(name))
        };
        let mut renames = (1..=cut).map(staged).collect::<Vec<_>>().into_iter();
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Rename
                    && let Some((staging, record)) = renames.next()
                {
                    fs::rename(&staging, &record).unwrap();
                }
            }),
        }));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let mut taken = Vec::new();
        for call in calls {
            taken.push(match call {
                Call::Create(shard, text) => {
                    let write = Write::Create(text.as_bytes().to_vec());
                    format!("{:?}", store.write(&key(shard), &write))
                }
                Call::Read(shard) => {
                    let text = |item: Item| String::from_utf8(item.value).unwrap();
                    let read = store.read(&key(shard));
                    format!("{:?}", read.map(|item| item.map(text)))
                }
                Call::Exact(shard) => {
                    let write = Write::Exact {
                        expect: Version::FIRST,
                        value: b"next".to_vec(),
                    };
                    format!("{:?}", store.write(&key(shard), &write))
                }
            });
        }
        let script = SCRIPT.take().expect("the script this case set");
        let synced = |outcome| {
            let sync = (RecordStep::DirectorySync, outcome);
            script.reached.iter().filter(|step| **step == sync).count()
        };
        let counts = (synced(Some(fault)), synced(None), script.outcomes.len());
        seen.push((case, taken, counts));
        drop(store);
        remove(&state);
    }
    let text =
        |outcomes: &[&str]| Vec::from_iter(outcomes.iter().map(|outcome| outcome.to_string()));
    let (unknown, unavailable) = ("Unknown", "Err(Unavailable)");
    let (committed, unsent) = ("Committed(Version(1))", "NotCommitted(Unsent)");
    assert_eq!(
        seen,
        [
            (
                "read",
                text(&[
                    unknown,
                    unknown,
                    unavailable,
                    committed,
                    unavailable,
                    unsent,
                    unsent
                ]),
                (1, 1, 0)
            ),
            (
                "create",
                text(&[unknown, unknown, committed, unavailable, unsent, unsent]),
                (1, 1, 0)
            ),
        ],
        "each case through one store value: the creates of shards 1 and 2, of which the first two (read) or the \
         first (create) end behind a rename that took effect and reported an error; the one failed sync of the \
         store directory, in the read of shard 1 or in the create of shard 2; the create of shard 3, whose \
         directory sync passes; a read of a key whose create ended ahead of its sync, and an exact write to \
         shards 1 and 2. Then the counts of directory syncs that failed and that passed, and of scripted \
         outcomes left unreached. Behind the failed sync no key of those creates is read or written again"
    );
}

#[test]
fn a_create_whose_look_at_its_name_and_directory_sync_both_fail_is_refused_as_unsynced() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script};
    use crate::bind::{INTERRUPTED, OPEN_RETRIES};

    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let mut seen = Vec::new();
    for (case, faulted) in [
        ("look and sync", Some(RecordStep::DirectorySync)),
        ("look", None),
        ("look and open", Some(RecordStep::DirectoryOpen)),
    ] {
        let state = state(&format!("unlooked-{}", case.replace(' ', "-")));
        let fault = |step| match step {
            RecordStep::DirectorySync => (step, sync_fault(&state)),
            _ => (step, Scripted::Errno(libc::EMFILE)),
        };
        SCRIPT.set(Some(Script {
            outcomes: Vec::from_iter(faulted.map(fault)),
            reached: Vec::new(),
            observe: Box::new(|step| {
                if step == RecordStep::Rename {
                    INTERRUPTED.set(OPEN_RETRIES + 1);
                }
            }),
        }));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let created = store.write(&key, &Write::Create(b"one".to_vec()));
        assert_eq!(
            INTERRUPTED.replace(0),
            0,
            "premise, {case}: the look at the record's name took every interrupted open"
        );
        let text = |item: Item| String::from_utf8(item.value).unwrap();
        let read = store.read(&key).map(|item| item.map(text));
        let exact = Write::Exact {
            expect: Version::FIRST,
            value: b"two".to_vec(),
        };
        let written = store.write(&key, &exact);
        let script = SCRIPT.take().expect("the script this case set");
        let syncs = |step: &&(RecordStep, _)| step.0 == RecordStep::DirectorySync;
        let syncs = script.reached.iter().filter(syncs).count();
        seen.push((case, created, read, written, syncs, script.outcomes.len()));
        drop(store);
        remove(&state);
    }
    assert_eq!(
        seen,
        [
            (
                "look and sync",
                Outcome::Unknown,
                Err(Unavailable),
                Outcome::NotCommitted(Refusal::Unsent),
                1,
                0
            ),
            (
                "look",
                Outcome::Unknown,
                Ok(Some("one".to_owned())),
                Outcome::Committed(Version::new(2).unwrap()),
                2,
                0
            ),
            (
                "look and open",
                Outcome::Unknown,
                Ok(Some("one".to_owned())),
                Outcome::Committed(Version::new(2).unwrap()),
                1,
                0
            ),
        ],
        "a create whose look at the record's name behind the rename fails, with the create's directory sync \
         failed or passed, or with the directory's open failed ahead of the sync: the create, a read, an exact \
         write, the directory syncs reached and the scripted outcomes left unreached. Behind the failed sync \
         the key is refused with no further sync; behind the passing one, and behind the failed open, the \
         read syncs the directory once and settles the key"
    );
}

#[test]
fn a_page_write_that_ends_denied_or_unsent_commits_no_saturated_page() {
    use crate::failover::records::CoveragePage;
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{Cover, Fencing, Interval, Progress, Withdraw};

    let state = state("page-linked");
    let mut lock = lock(&state);
    let Opened { mut client, .. } = volume_open(&mut lock, "vol-0a", Reach::Shared).unwrap();
    let shard = Shard::new(SHARD + 1).unwrap();
    let paged = ShardRecord {
        shard,
        page_cap: NonZeroU32::new(4096).unwrap(),
        ..shard_record(&state)
    };
    let created = client.create_shard(paged).unwrap();
    let session = Session::activate(client.bump(&created).unwrap()).unwrap();
    let mut fencing = Fencing::new(created.value(), &session, 4).unwrap();
    assert_eq!(
        fencing.fence(&mut client, 0),
        Ok(Progress::Done),
        "premise: the tenure fenced the shard's one page"
    );
    let (page, second) = (state.join("soak-store/page-2-0"), state.join("second-name"));
    let entry = (
        [7; 32],
        Interval::new(CacheVersion(5), CacheVersion(9)).unwrap(),
    );
    let mut seen = Vec::new();
    for case in ["linked", "unread", "failed sync", "control"] {
        let (linked, fenced) = (case == "linked", fs::read(&page).unwrap());
        if linked {
            fs::hard_link(&page, &second).unwrap();
        }
        if case == "unread" {
            UNREAD.set(Some(libc::EIO));
        }
        let failed = std::rc::Rc::new(std::cell::Cell::new(0));
        if case == "failed sync" {
            let fails = std::rc::Rc::clone(&failed);
            SLOT_STEPS.set(Some(Box::new(move |_, _| {
                fails.set(fails.get() + 1);
                match fails.get() {
                    1 => Err(io::Error::from_raw_os_error(libc::EIO)),
                    _ => Ok(()),
                }
            })));
        }
        let mut covered = fencing.cover_begin(&[entry]).map(|request| {
            let reply = request.expect("every page is fenced").run(&mut client);
            if linked {
                fs::remove_file(&second).unwrap();
            }
            fencing.cover_end(reply)
        });
        while let Ok(Ok(Cover::Next(next))) = covered {
            covered = Ok(fencing.cover_end(next.run(&mut client)));
        }
        drop(SLOT_STEPS.take());
        assert_eq!(
            UNREAD.take(),
            None,
            "premise, {case}: the page write's name check took the scripted metadata error"
        );
        let covered = covered.and_then(|covered| {
            covered.map(|cover| match cover {
                Cover::Done => "done",
                Cover::Unresolved => "unresolved",
                Cover::Throttled => "throttled",
                Cover::Rebased => "rebased",
                Cover::Next(_) => "next",
            })
        });
        let held = failed_sync::record_of(&File::open(&page).unwrap()).expect("the page");
        let saturated = CoveragePage::decode(&held.value).unwrap().saturated;
        let kept = fs::read(&page).unwrap() == fenced;
        seen.push((case, covered, failed.get().min(2), kept, saturated));
        if case != "control" {
            fencing = Fencing::new(created.value(), &session, 4).unwrap();
            assert_eq!(fencing.fence(&mut client, 0), Ok(Progress::Done));
        }
    }
    drop(client);
    drop(lock);
    remove(&state);
    let denied = Withdraw::Store(StoreError::Refused(Refusal::Denied));
    assert_eq!(
        seen,
        [
            ("linked", Err(denied), 0, true, false),
            ("unread", Ok("unresolved"), 0, true, false),
            ("failed sync", Ok("unresolved"), 1, true, false),
            ("control", Ok("done"), 0, false, false)
        ],
        "each case: the page record under a second name at the write, a metadata read of the write's name check \
         failed, the write's first slot step failed once, or none of these; the cover; the slot steps the \
         failing hook heard, counted to two; whether the page record keeps the bytes of its fence; and whether \
         the page record is saturated"
    );
}

#[test]
fn an_exact_write_whose_base_write_back_or_renewal_fails_is_unsent_and_leaves_the_other_slot_unwritten()
 {
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let exact = |expect: u64, text: &str| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: text.as_bytes().to_vec(),
    };
    let (sync, len) = (SlotStep::Sync, SLOT_HEAD + 3);
    let wrote = |at| SlotStep::Write { at, len };
    let mut seen = Vec::new();
    let eio = |step| Some((step, Scripted::Errno(libc::EIO)));
    for (case, fails, renewal) in [
        ("base write", 2, None),
        ("base sync", 3, None),
        ("control", 0, None),
        ("renewal write", 0, Some(eio(RecordStep::Write))),
        ("renewal sync", 0, Some(eio(RecordStep::FileSync))),
        ("renewal", 0, Some(None)),
    ] {
        let state = state(&format!("base-{}", case.replace(' ', "-")));
        let record = state.join("shard-1");
        let mut writer = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        assert_eq!(
            [
                writer.write(&key, &Write::Create(b"one".to_vec())),
                writer.write(&key, &exact(1, "two"))
            ],
            [1, 2].map(|at| Outcome::Committed(Version::new(at).unwrap())),
            "{case}: premise: the record stands at version 2 in its second slot"
        );
        let condition = Outcome::NotCommitted(Refusal::Condition);
        assert_eq!(
            writer.write(&key, &exact(1, "ten")),
            condition,
            "{case}: premise: a refused write leaves the record unsettled"
        );
        let mut store = match renewal {
            None => writer,
            Some(_) => {
                drop(writer);
                LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap()
            }
        };
        let before = fs::read(&record).unwrap();
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let steps = std::rc::Rc::clone(&heard);
        SLOT_STEPS.set(Some(Box::new(move |_, step| {
            steps.borrow_mut().push(step);
            match steps.borrow().len() == fails {
                true => Err(io::Error::from_raw_os_error(libc::EIO)),
                false => Ok(()),
            }
        })));
        let fault: Vec<_> = renewal.flatten().into_iter().collect();
        let (written, _) = scripted_run(&fault, |_| {}, || store.write(&key, &exact(2, "six")));
        let written = (written, heard.take());
        drop(SLOT_STEPS.take());
        let kept = fs::read(&record).unwrap() == before;
        let again = store.write(&key, &exact(2, "six"));
        let held = failed_sync::record_of(&File::open(&record).unwrap());
        let held = held.map(|item| (item.version.get(), String::from_utf8(item.value).unwrap()));
        seen.push((case, written, kept, again, held));
        drop(store);
        remove(&state);
    }
    let unsent = Outcome::NotCommitted(Refusal::Unsent);
    let third = Outcome::Committed(Version::new(3).unwrap());
    let six = Some((3, "six".to_owned()));
    assert_eq!(
        seen,
        [
            (
                "base write",
                (unsent, vec![sync, wrote(SECOND)]),
                true,
                third,
                six.clone()
            ),
            (
                "base sync",
                (unsent, vec![sync, wrote(SECOND), sync]),
                true,
                third,
                six.clone()
            ),
            (
                "control",
                (third, vec![sync, wrote(SECOND), sync, wrote(0), sync]),
                false,
                Outcome::NotCommitted(Refusal::Condition),
                six.clone()
            ),
            (
                "renewal write",
                (unsent, vec![sync]),
                true,
                third,
                six.clone()
            ),
            (
                "renewal sync",
                (unsent, vec![sync]),
                true,
                third,
                six.clone()
            ),
            (
                "renewal",
                (third, vec![sync, wrote(0), sync]),
                false,
                Outcome::NotCommitted(Refusal::Condition),
                six
            ),
        ],
        "an exact write at version 2 of a record whose base slot stands at the second offset, through the store \
         value that wrote it and left it unsettled, and through a later one, which renews it: the write with the slot steps it reached, the step that fails being its \
         last; whether the record file keeps every byte; the same write again with no failure; and the record \
         the file holds behind both"
    );
}

#[test]
fn a_create_whose_installed_file_fails_the_store_s_admission_is_not_credited_as_committed() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let one = Item {
        version: Version::FIRST,
        value: b"one".to_vec(),
    };
    let mut seen = Vec::new();
    for case in ["second link", "control"] {
        let state = state(&format!("admitted-{}", case.replace(' ', "-")));
        let (record, other) = (state.join("shard-1"), state.join("second-name"));
        let staged = state.join(format!("shard-1{}", crate::bind::STAGING_SUFFIX));
        let (to, mut links) = (other.clone(), case == "second link");
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Rename && std::mem::take(&mut links) {
                    fs::hard_link(&staged, &to).unwrap();
                }
            }),
        }));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let created = store.write(&key, &Write::Create(one.value.clone()));
        drop(SCRIPT.take());
        let links = fs::metadata(&record).unwrap().nlink();
        let read = store.read(&key);
        if case == "second link" {
            fs::remove_file(&other).unwrap();
        }
        let alone = store.read(&key);
        seen.push((case, created, links, read, alone));
        drop(store);
        remove(&state);
    }
    assert_eq!(
        seen,
        [
            (
                "second link",
                Outcome::Unknown,
                2,
                Err(Unavailable),
                Ok(Some(one.clone()))
            ),
            (
                "control",
                Outcome::Committed(Version::FIRST),
                1,
                Ok(Some(one.clone())),
                Ok(Some(one))
            ),
        ],
        "a create whose staging file gains a second name ahead of its rename, and one whose staging file keeps \
         one name: the create, the link count of the installed record, a read, and a read once the record \
         stands under one name"
    );
}

#[test]
fn a_create_under_a_umask_that_clears_an_owner_bit_installs_a_record_of_mode_0600() {
    crate::bind::fixture::in_own_working_directory(|| {
        let key = Key::Shard(Shard::new(SHARD).unwrap());
        let one = Item {
            version: Version::FIRST,
            value: b"one".to_vec(),
        };
        let mut seen = Vec::new();
        for mask in [0o177, 0o277] {
            let state = state(&format!("umask-{mask:o}"));
            let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
            // SAFETY: `umask` takes the mask by value and always returns the previous mask.
            // `in_own_working_directory` gives this thread private file system attributes, so the mask changes
            // for this thread alone.
            let before = unsafe { libc::umask(mask) };
            let plain = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(state.join("plain"))
                .and_then(|file| file.metadata())
                .map(|meta| meta.mode() & 0o777);
            let created = store.write(&key, &Write::Create(one.value.clone()));
            // SAFETY: `umask` takes `before` by value and restores the mask in effect before `umask(mask)`.
            unsafe { libc::umask(before) };
            assert_eq!(
                plain.ok(),
                Some(0o600 & !mask),
                "premise: a plain create of mode 0600 under the umask {mask:o} takes its mode from the umask; \
                 a default ACL on the scratch directory sets the mode in the umask's place"
            );
            fs::remove_file(state.join("plain")).unwrap();
            let mode = fs::metadata(state.join("shard-1")).map(|meta| meta.mode() & 0o777);
            seen.push((mask, created, mode.ok(), store.read(&key)));
            drop(store);
            remove(&state);
        }
        let committed = |mask| {
            let created = Outcome::Committed(Version::FIRST);
            (mask, created, Some(0o600), Ok(Some(one.clone())))
        };
        assert_eq!(
            seen,
            [committed(0o177), committed(0o277)],
            "a create under a umask that keeps both owner bits of mode 0600, and under one that clears the \
             owner's write bit: the create, the installed record's mode, and a read"
        );
    });
}

/// A first run that stopped after seeding the empty watermark resumes: the next run creates shard 1 and takes the
/// first session.
#[test]
fn a_seeded_watermark_without_a_shard_record_resumes_the_first_run() {
    let state = state("seeded");
    let mut lock = lock(&state);
    let (dir, _) = store_dir(&lock).unwrap();
    FileLog::new(dir.at("watermark"))
        .unwrap()
        .record(&Watermark::default())
        .unwrap();
    let first = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!((first.generation().get(), first.epoch().get()), (1, 2));
    assert!(dir.at("shard-1").exists());
    drop(lock);
    remove(&state);
}

/// A watermark older than the shard record, as a run that stopped after its shard write and before its watermark
/// write leaves, admits the next run, whose session is above every earlier one.
#[test]
fn a_shard_record_ahead_of_its_watermark_keeps_sessions_rising() {
    let state = state("ahead");
    let mut lock = lock(&state);
    let watermark = state.join("soak-store/watermark");
    let first = volume_session(&mut lock, "vol-0a").unwrap().get();
    let earlier = fs::read(&watermark).unwrap();
    let second = volume_session(&mut lock, "vol-0a").unwrap().get();
    fs::write(&watermark, &earlier).unwrap();
    let third = volume_session(&mut lock, "vol-0a").unwrap().get();
    assert!(first < second && second < third, "{first} {second} {third}");
    drop(lock);
    remove(&state);
}

/// The bounded reader admits a regular file of exactly its bound and refuses one byte more, a FIFO, a directory
/// and metadata its predicate refuses, each as `InvalidData`.
#[test]
fn the_bounded_reader_admits_regular_files_up_to_its_bound() {
    let state = state("reader");
    let file = state.join("file");
    Mappings::write_bytes(&file, &[1; 16]).unwrap();
    assert_eq!(Mappings::read_bytes(&file, 16, |_| true).unwrap(), [1; 16]);
    let refused = |path: &Path, bound, accept: bool| {
        Mappings::read_bytes(path, bound, |_| accept).map_err(|error| error.kind())
    };
    assert_eq!(refused(&file, 15, true), Err(io::ErrorKind::InvalidData));
    assert_eq!(refused(&file, 16, false), Err(io::ErrorKind::InvalidData));
    assert_eq!(refused(&state, 16, true), Err(io::ErrorKind::InvalidData));
    let fifo_path = state.join("fifo");
    let fifo = std::ffi::CString::new(fifo_path.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert_eq!(
        refused(&fifo_path, 16, true),
        Err(io::ErrorKind::InvalidData)
    );
    remove(&state);
}

fn second_single_reach_create(
    state: &Path,
    reach: Reach,
    generation: u64,
) -> Result<(), StoreError> {
    let mut lock = lock(state);
    let Opened { mut client, .. } = volume_open(&mut lock, "vol-0a", reach).unwrap();
    let second = ShardRecord {
        shard: Shard::new(SHARD + 1).unwrap(),
        generation: ShardGeneration::new(generation).unwrap(),
        reach: Reach::Instance,
        ..shard_record(state)
    };
    client.create_shard(second).map(drop)
}

#[test]
fn a_store_opened_on_either_reach_creates_a_single_reach_record_at_generation_1_and_refuses_one_at_generation_2()
 {
    let refused = StoreError::Codec(crate::failover::records::CodecError::Version);
    for (name, reach) in [
        ("create-shared", Reach::Shared),
        ("create-single", Reach::Instance),
    ] {
        let state = state(name);
        let second = state.join(STORE_DIR).join(format!("shard-{}", SHARD + 1));
        assert_eq!(
            second_single_reach_create(&state, reach, 2),
            Err(refused),
            "{reach:?}"
        );
        assert!(
            !second.exists(),
            "{reach:?}: the refused create writes no record"
        );
        assert_eq!(
            second_single_reach_create(&state, reach, 1),
            Ok(()),
            "{reach:?}"
        );
        assert!(second.exists(), "{reach:?}: the create wrote its record");
        assert_eq!(shard_record(&state).reach, reach, "the store's own record");
        remove(&state);
    }
}

/// The opens, reads and changes of one directory and of its immediate entries, from an inotify watch. The watch
/// asks for every event but the two close events, so a handle opened ahead of the watch adds no event at its close.
struct Watch(fs::File);

impl Watch {
    fn of(dir: &Path) -> Self {
        use std::os::fd::{AsRawFd, FromRawFd};
        // SAFETY: `inotify_init1` takes flags alone and returns a new descriptor or -1.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            let refused = io::Error::last_os_error();
            panic!("{}", crate::bind::fixture::inotify_premise(refused));
        }
        // SAFETY: `fd` is an open descriptor that this function alone owns.
        let watch = unsafe { fs::File::from_raw_fd(fd) };
        let path = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()).unwrap();
        let mask = libc::IN_ALL_EVENTS & !(libc::IN_CLOSE_WRITE | libc::IN_CLOSE_NOWRITE);
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        let added = unsafe { libc::inotify_add_watch(watch.as_raw_fd(), path.as_ptr(), mask) };
        let failed = io::Error::last_os_error();
        assert!(added >= 0, "watching {}: {failed}", dir.display());
        Self(watch)
    }

    /// Drains the queue and returns the name each event carries, `.` for an event that carries none: an event on
    /// the directory itself, or the kernel's report of a queue that overflowed.
    fn touched(&mut self) -> BTreeSet<String> {
        use std::io::Read;
        /// The bytes of an event before its name: the watch, the mask, the cookie and the name's length.
        const HEADER: usize = 16;
        let (mut names, mut events) = (BTreeSet::new(), [0_u8; 4096]);
        loop {
            let read = match self.0.read(&mut events) {
                Ok(0) => return names,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return names,
                Err(error) => panic!("{error}"),
            };
            // The kernel returns whole events, each a header and its name padded with NUL bytes.
            let mut rest = &events[..read];
            while let Some((header, after)) = rest.split_first_chunk::<HEADER>() {
                let [.., l0, l1, l2, l3] = *header;
                let (name, after) = after.split_at(u32::from_ne_bytes([l0, l1, l2, l3]) as usize);
                let name = name.split(|&byte| byte == 0).next().unwrap_or_default();
                names.insert(match name {
                    [] => ".".to_owned(),
                    name => String::from_utf8_lossy(name).into_owned(),
                });
                rest = after;
            }
        }
    }
}

/// Each entry of a directory by name: its inode, its mode and its bytes.
type Entries = BTreeMap<String, (u64, u32, Vec<u8>)>;

/// The entries of `dir`, each of which must be a regular file.
fn entries(dir: &Path) -> Entries {
    let read = |entry: io::Result<fs::DirEntry>| {
        let entry = entry.unwrap();
        let meta = entry.metadata().unwrap();
        assert!(meta.is_file(), "{:?} is a regular file", entry.path());
        let held = (meta.ino(), meta.mode(), fs::read(entry.path()).unwrap());
        (entry.file_name().into_string().unwrap(), held)
    };
    fs::read_dir(dir).unwrap().map(read).collect()
}

/// `aside` appends `.aside` to the raw bytes of `dir`, preserving non-UTF-8 names.
fn aside(dir: &Path) -> PathBuf {
    let mut aside = dir.as_os_str().to_owned();
    aside.push(".aside");
    PathBuf::from(aside)
}

/// Renames the directory `dir` to the same path with `.aside` appended and makes a directory of mode `mode` under
/// its name. Returns the path the directory moved to.
fn set_aside(dir: &Path, mode: u32) -> PathBuf {
    let aside = aside(dir);
    fs::rename(dir, &aside).unwrap();
    DirBuilder::new().mode(mode).create(dir).unwrap();
    fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
    aside
}

/// `identity` returns the device and inode of the directory at `path`; a rename of the directory keeps both.
fn identity(path: &Path) -> (u64, u64) {
    let meta = fs::symlink_metadata(path).unwrap();
    assert!(meta.is_dir(), "{path:?} is a directory");
    (meta.dev(), meta.ino())
}

/// `sync_fault` targets `EIO` at syncs matching the device and inode captured from `path` at call time.
fn sync_fault(path: &Path) -> crate::bind::record_step::Scripted {
    let (device, inode) = identity(path);
    crate::bind::record_step::Scripted::ErrnoOn {
        errno: libc::EIO,
        device,
        inode,
    }
}

#[test]
fn the_aside_path_keeps_every_byte_of_a_name_that_is_no_utf8_text() {
    use std::os::unix::ffi::OsStrExt;
    let named = Path::new(std::ffi::OsStr::from_bytes(b"/state/so\xffak"));
    assert_eq!(
        aside(named).as_os_str().as_bytes(),
        b"/state/so\xffak.aside"
    );
}

/// Removes the directory `dir` with the files in it.
fn remove_dir(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    fs::remove_dir(dir).unwrap();
}

/// A state directory whose store directory was renamed aside, with another directory left under its name.
struct Replaced {
    /// The store directory under its new name, `soak-store.aside`.
    aside: PathBuf,
    /// The private directory that took the store's name, the entries planted in it, and a watch on it that
    /// began behind the planting.
    named: PathBuf,
    planted: Entries,
    watch: Watch,
}

impl Replaced {
    /// Renames the store directory of `state` aside and makes a private directory under its name that holds
    /// `planted`, each name with its bytes.
    fn of(state: &Path, planted: &[(&str, &[u8])]) -> Self {
        let named = state.join(STORE_DIR);
        let aside = set_aside(&named, 0o700);
        for (name, bytes) in planted {
            Mappings::write_bytes(&named.join(name), bytes).unwrap();
        }
        let planted = entries(&named);
        let watch = Watch::of(&named);
        Self {
            aside,
            named,
            planted,
            watch,
        }
    }

    /// A control of the watch: opens the directory under the name and each planted entry, and returns the names
    /// the watch reports for those opens beside the names opened.
    fn opened(&mut self) -> [BTreeSet<String>; 2] {
        let dir = fs::File::open(&self.named).unwrap();
        let files = self.planted.keys().map(|name| self.named.join(name));
        let files: Vec<_> = files.map(|path| fs::File::open(path).unwrap()).collect();
        let seen = self.watch.touched();
        drop((dir, files));
        let names = self.planted.keys().cloned();
        [seen, names.chain([".".to_owned()]).collect()]
    }

    /// Removes the directory moved aside with the files in it, then `state` as [`remove`] does.
    fn remove(self, state: &Path) {
        remove_dir(&self.aside);
        remove(state);
    }
}

/// A store directory that is renamed aside after its check, with a directory holding an earlier run's records
/// left under its name, redirects no open. The run takes the session after the last one from the directory the
/// check opened, a shard create through the run's client writes its records there and raises the watermark in
/// place, and no entry of the directory under the name is opened, created or changed.
#[test]
fn a_store_directory_replaced_behind_its_check_redirects_no_open() {
    let state = state("replaced");
    let mut lock = lock(&state);
    let store = state.join(STORE_DIR);
    let first = volume_session(&mut lock, "vol-0a").unwrap().epoch().get();
    let earlier = entries(&store);
    let last = volume_session(&mut lock, "vol-0a").unwrap().epoch().get();
    assert_eq!((first, last), (2, 4), "premise: two runs bumped the record");
    assert_eq!(
        earlier.keys().collect::<Vec<_>>(),
        ["page-1-0", "shard-1", "watermark"],
        "premise: the first run's records"
    );
    // The watermark file stays open across the run, so no later file takes its inode number.
    let mark = fs::File::open(store.join("watermark")).unwrap();
    let marked = fs::read(store.join("watermark")).unwrap();

    let (dir, owner) = store_dir(&lock).unwrap();
    let planted = earlier.iter().map(|(name, held)| (&**name, &*held.2));
    let mut replaced = Replaced::of(&state, &planted.collect::<Vec<_>>());
    let volume = VolumeId::new("vol-0a").unwrap();
    let Opened {
        session,
        mut client,
        ..
    } = open_in(dir, owner, &volume, Reach::Shared).unwrap();
    let shard = Shard::new(SHARD).unwrap();
    let record = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
    let second = ShardRecord {
        shard: Shard::new(SHARD + 1).unwrap(),
        ..record.into_value()
    };
    let created = client.create_shard(second).map(drop);
    let touched = replaced.watch.touched();
    drop(client);

    assert_eq!(
        (session.epoch().get(), created, touched),
        (6, Ok(()), BTreeSet::new()),
        "the session follows the last one and nothing reaches the directory under the name"
    );
    let [seen, opened] = replaced.opened();
    assert_eq!(seen, opened, "control: the watch reports each open");
    assert_eq!(
        entries(&replaced.named),
        replaced.planted,
        "the planted records stand"
    );
    let held = entries(&replaced.aside);
    assert_eq!(
        held.keys().collect::<Vec<_>>(),
        ["page-1-0", "page-2-0", "shard-1", "shard-2", "watermark"],
        "the run's writes stand in the directory its check opened"
    );
    let marks = |bytes: &[u8]| {
        let stood = Watermark::decode(bytes).expect("the watermark decodes");
        [SHARD, SHARD + 1].map(|shard| {
            let mark = stood.shard_mark(Shard::new(shard).unwrap());
            mark.map(|(version, value)| (version.get(), value))
        })
    };
    assert_eq!(
        marks(&marked),
        [Some((3, (1, 2))), None],
        "premise: ahead of the run the watermark holds shard 1's mark of the second bump and none of shard 2"
    );
    assert_eq!(
        (
            mark.metadata().unwrap().nlink(),
            marks(&held["watermark"].2)
        ),
        (0, [Some((4, (1, 3))), Some((1, (1, 3)))]),
        "(the links of the file that stood before the run, which its reload replaced; the watermark, raised to \
         the run's bump and the created shard)"
    );
    drop(lock);
    replaced.remove(&state);
}

/// A first run whose store directory is renamed aside after its check, with an empty directory left under its
/// name, creates its shard record, its page and its watermark in the directory the check opened and leaves the
/// directory under the name empty and unopened.
#[test]
fn a_first_run_whose_store_directory_is_replaced_behind_its_check_creates_nothing_under_the_name() {
    let state = state("replaced-first");
    let lock = lock(&state);
    let (dir, owner) = store_dir(&lock).unwrap();
    let mut replaced = Replaced::of(&state, &[]);
    let volume = VolumeId::new("vol-0a").unwrap();
    let opened = open_in(dir, owner, &volume, Reach::Shared).map(|opened| opened.session);
    let touched = replaced.watch.touched();

    assert_eq!(
        (opened.map(|session| session.epoch().get()), touched),
        (Ok(2), BTreeSet::new()),
        "the first session is taken and nothing reaches the directory under the name"
    );
    let [seen, opened] = replaced.opened();
    assert_eq!(seen, opened, "control: the watch reports the open");
    assert_eq!(
        entries(&replaced.named),
        Entries::new(),
        "the directory under the name stays empty"
    );
    assert_eq!(
        entries(&replaced.aside).keys().collect::<Vec<_>>(),
        ["page-1-0", "shard-1", "watermark"],
        "the first run's records stand in the directory its check opened"
    );
    drop(lock);
    replaced.remove(&state);
}

/// The first lookup of the watermark reads the held directory. The directory the check opened holds a watermark
/// with the shard's mark and no shard record, and the directory left under its name holds a watermark with no
/// mark: the run refuses on the held mark, writes nothing, and opens nothing under the name. A lookup by the name
/// would read the unmarked watermark and create the shard.
#[test]
fn a_marked_watermark_in_the_held_directory_refuses_whatever_watermark_stands_under_the_name() {
    let state = state("replaced-mark");
    let mut lock = lock(&state);
    let store = state.join(STORE_DIR);
    volume_session(&mut lock, "vol-0a").unwrap();
    fs::remove_file(store.join("shard-1")).unwrap();
    let marked = fs::read(store.join("watermark")).unwrap();
    let unmarked = Watermark::default().encode().unwrap();
    assert_ne!(marked, unmarked, "premise: the two watermarks differ");

    let (dir, owner) = store_dir(&lock).unwrap();
    let mut replaced = Replaced::of(&state, &[("watermark", &unmarked)]);
    let volume = VolumeId::new("vol-0a").unwrap();
    let refused = open_in(dir, owner, &volume, Reach::Shared).map(|opened| opened.session.get());
    let touched = replaced.watch.touched();

    let refused = refused.unwrap_err();
    assert!(refused.contains("holds its mark"), "{refused}");
    assert_eq!(touched, BTreeSet::new(), "nothing under the name is opened");
    let [seen, opened] = replaced.opened();
    assert_eq!(seen, opened, "control: the watch reports each open");
    assert_eq!(entries(&replaced.named), replaced.planted);
    let held = entries(&replaced.aside);
    assert_eq!(
        (
            held.keys().map(|name| &**name).collect::<Vec<_>>(),
            &held["watermark"].2
        ),
        (vec!["page-1-0", "watermark"], &marked),
        "the refusal creates no shard record and leaves the held watermark's bytes"
    );
    drop(lock);
    replaced.remove(&state);
}

/// The opener answers a watermark reload's `InvalidData` and `NotFound` with its restore step, since those kinds
/// state the log's own contents. A reload that converts a log of the other format the build reads, and whose
/// record is refused over its own staging entry with the log in place, returns neither kind: the opener reads it
/// as an I/O failure of the open and names no restore, where it reads the same reload over a log that does not
/// decode as the records' refusal.
#[test]
fn a_refused_record_of_a_converting_reload_is_no_refusal_of_the_store_s_records() {
    use std::os::unix::fs::OpenOptionsExt;

    use crate::bind::LINKED;

    const CONVERTED: &[u8] = include_bytes!("../storage/store/fixtures/watermark-v2.marks");
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "soak-converting", 0o700);
    let (path, staged) = (directory.join("watermark"), directory.join("watermark.tmp"));
    let put = |bytes: &[u8]| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        std::io::Write::write_all(&mut file, bytes).unwrap();
    };
    let reload = || {
        let mut log = crate::storage::store::FileLog::new(path.clone()).unwrap();
        crate::storage::store::WatermarkLog::reload(&mut log).map(drop)
    };
    put(CONVERTED);
    // The record's staging entry goes behind the writer's link of it, ahead of the writer's look at that name.
    LINKED.set(Some(Box::new(move || fs::remove_file(&staged).unwrap())));
    let refused = reload();
    assert!(LINKED.take().is_none(), "the record linked its file");
    let refused = unopened(refused.unwrap_err(), &directory);
    assert!(
        matches!(refused, Unopened::Other(_)),
        "a record refused over its staging entry: {}",
        refused.text()
    );
    assert!(fs::read(&path).unwrap() == CONVERTED, "the log stands");

    let mut torn = CONVERTED.to_vec();
    torn[200] ^= 1;
    fs::remove_file(&path).unwrap();
    put(&torn);
    let undecoded = unopened(reload().unwrap_err(), &directory);
    assert!(
        matches!(undecoded, Unopened::Records(_)),
        "a log that does not decode: {}",
        undecoded.text()
    );
    fs::remove_dir_all(&directory).unwrap();
}

/// A symbolic link under the shard record's or the watermark's name refuses with its target unopened: the record's
/// open for reading and its open for writing, the watermark's reload, and the watermark's first lookup while no
/// shard record stands. Each target is a private file holding the bytes the entry held, so an open that followed
/// the link would read a valid entry.
#[test]
fn a_linked_record_or_watermark_refuses_with_its_target_unopened() {
    let state = state("linked");
    let mut lock = lock(&state);
    let (store, targets) = (state.join(STORE_DIR), state.join("targets"));
    volume_session(&mut lock, "vol-0a").unwrap();
    DirBuilder::new().mode(0o700).create(&targets).unwrap();
    let mut watch = Watch::of(&targets);
    // Moves the entry's bytes to a private file among the targets and leaves a link to it under the entry's name.
    let link = |name: &str, watch: &mut Watch| {
        let (entry, target) = (store.join(name), targets.join(name));
        Mappings::write_bytes(&target, &fs::read(&entry).unwrap()).unwrap();
        fs::remove_file(&entry).unwrap();
        std::os::unix::fs::symlink(&target, &entry).unwrap();
        assert_ne!(watch.touched(), BTreeSet::new(), "control: the watch sees");
    };
    let unlink = |name: &str| fs::rename(targets.join(name), store.join(name)).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let mut local = LocalStore::over(HeldDir::open(&store).unwrap(), owner()).unwrap();
    let item = local.read(&key).unwrap().expect("the shard record");
    let exact = Write::Exact {
        expect: item.version,
        value: item.value,
    };

    link("shard-1", &mut watch);
    let written = local.write(&key, &exact);
    drop(local);
    let read = volume_session(&mut lock, "vol-0a").map(|session| session.get());
    assert_eq!(
        (read.is_err(), written, watch.touched()),
        (
            true,
            Outcome::NotCommitted(Refusal::Unsent),
            BTreeSet::new()
        ),
        "a linked record: {read:?}"
    );
    unlink("shard-1");

    link("watermark", &mut watch);
    let reload = volume_session(&mut lock, "vol-0a").map(|session| session.get());
    let kept = state.join("shard-1.kept");
    fs::rename(store.join("shard-1"), &kept).unwrap();
    let lookup = volume_session(&mut lock, "vol-0a").map(|session| session.get());
    fs::rename(&kept, store.join("shard-1")).unwrap();
    for refused in [reload, lookup] {
        let refused = refused.unwrap_err();
        assert!(refused.starts_with("soak watermark"), "{refused}");
    }
    assert_eq!(watch.touched(), BTreeSet::new(), "a linked watermark");
    drop(fs::File::open(targets.join("watermark")).unwrap());
    assert_eq!(
        watch.touched(),
        BTreeSet::from(["watermark".to_owned()]),
        "control: the watch reports an open of a target"
    );
    unlink("watermark");

    let direct = volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get());
    assert_eq!(direct, Ok(4), "control: the entries themselves admit a run");
    drop(lock);
    remove_dir(&targets);
    remove(&state);
}

/// Runs `change` behind `step` of the `store_dir` that `call` makes on this thread.
fn behind_step<T>(step: Admission, change: impl FnOnce() + 'static, call: impl FnOnce() -> T) -> T {
    BEHIND.set(Some((step, Box::new(change))));
    let value = call();
    assert!(BEHIND.take().is_none(), "premise: {step:?} was reached");
    value
}

/// `store_dir` judges the state directory it opened: a directory open to its group that takes the state
/// directory's name behind the owner lock's rule refuses, and no store directory is created in it or in the
/// directory the rule admitted.
#[test]
fn a_state_directory_replaced_behind_the_rule_refuses_on_the_opened_directory() {
    let state = state("admit-rule");
    let lock = lock(&state);
    let named = state.clone();
    let refused = behind_step(
        Admission::Rule,
        move || drop(set_aside(&named, 0o750)),
        || store_dir(&lock).map(drop),
    );
    let aside = aside(&state);
    let refused = refused.unwrap_err();
    assert!(
        refused.ends_with("the opened directory differs"),
        "{refused}"
    );
    assert_eq!(
        [&state, &aside].map(|dir| dir.join(STORE_DIR).exists()),
        [false, false],
        "no store directory is created"
    );
    fs::remove_dir(&state).unwrap();
    fs::rename(&aside, &state).unwrap();
    drop(lock);
    remove(&state);
}

/// `store_dir` requires the opened state directory to match the directory held by `lock`. When a private
/// directory owned by the same user replaces the locked directory at the state path during `Admission::Rule`,
/// `store_dir` returns the rule's refusal and creates no store directory in either directory.
#[test]
fn a_private_directory_at_the_state_path_behind_the_rule_refuses_as_another_than_the_locked_one() {
    let state = state("admit-rule-private");
    let lock = lock(&state);
    let named = state.clone();
    let refused = behind_step(
        Admission::Rule,
        move || drop(set_aside(&named, 0o700)),
        || store_dir(&lock).map(drop),
    );
    let aside = aside(&state);
    let modes = [&aside, &state].map(|dir| fs::metadata(dir).unwrap().mode() & 0o777);
    assert_eq!(
        modes,
        [0o700, 0o700],
        "premise: the locked directory and the one at its path are both private"
    );
    let locked = |dir: &Path| lock.directory().is(&fs::metadata(dir).unwrap()).unwrap();
    assert_eq!(
        [&aside, &state].map(|dir| locked(dir)),
        [true, false],
        "premise: the lock holds the directory set aside, and another stands at its path"
    );
    let refused = refused.unwrap_err();
    assert_eq!(
        refused,
        "soak store: the state directory must be a 0700 directory of this user under ancestors only root or this \
         user can write, outside /run and /var/run, on ext2, ext3, ext4, XFS, Btrfs, F2FS, bcachefs or overlayfs: \
         the opened directory differs"
    );
    assert_eq!(
        [&state, &aside].map(|dir| dir.join(STORE_DIR).exists()),
        [false, false],
        "no store directory is created"
    );
    fs::remove_dir(&state).unwrap();
    fs::rename(&aside, &state).unwrap();
    drop(lock);
    remove(&state);
}

#[test]
fn a_state_directory_replaced_behind_its_open_receives_no_store_directory() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script};
    for (case, faulted) in [("admit-state", false), ("admit-state-sync", true)] {
        let state = state(case);
        let lock = lock(&state);
        let fault = sync_fault(&state);
        let watch = std::rc::Rc::new(std::cell::Cell::new(None));
        let (named, placed) = (state.clone(), watch.clone());
        let replace = move || {
            drop(set_aside(&named, 0o700));
            placed.set(Some(Watch::of(&named)));
        };
        SCRIPT.set(Some(Script {
            outcomes: Vec::from_iter(faulted.then_some((RecordStep::DirectorySync, fault))),
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        let held = behind_step(Admission::State, replace, || store_dir(&lock).map(drop));
        let reached = SCRIPT.take().expect("the script this case set").reached;
        let aside = aside(&state);
        let mut watch = watch.take().expect("the replacement's watch");
        let refusal = "soak store: Input/output error (os error 5)".to_owned();
        assert_eq!(
            (held, watch.touched(), entries(&state)),
            (
                if faulted { Err(refusal) } else { Ok(()) },
                BTreeSet::new(),
                Entries::new()
            ),
            "{case}: nothing reaches the directory under the name"
        );
        assert_eq!(
            reached,
            [
                (RecordStep::DirectoryOpen, None),
                (RecordStep::DirectorySync, faulted.then_some(fault))
            ],
            "{case}: one directory is synced, and the fault for the opened directory answers its sync"
        );
        let made = fs::symlink_metadata(aside.join(STORE_DIR)).unwrap();
        assert!(made.is_dir() && made.mode() & 0o777 == 0o700, "{case}");
        fs::remove_dir(&state).unwrap();
        fs::rename(&aside, &state).unwrap();
        drop(lock);
        remove(&state);
    }
}

#[test]
fn a_state_directory_replaced_between_its_open_and_its_check_is_judged_as_opened() {
    for (case, opened, placed) in [("state-open", 0o750, 0o700), ("state-shut", 0o700, 0o750)] {
        let state = state(case);
        let lock = lock(&state);
        let named = state.clone();
        let replace = move || {
            let aside = set_aside(&named, placed);
            fs::set_permissions(&aside, fs::Permissions::from_mode(opened)).unwrap();
        };
        let judged = behind_step(Admission::Open, replace, || store_dir(&lock).map(drop));
        let aside = aside(&state);
        let modes = [&aside, &state].map(|dir| fs::metadata(dir).unwrap().mode() & 0o777);
        assert_eq!(
            modes,
            [opened, placed],
            "{case}: premise: the opened directory and the one at its path differ in mode"
        );
        let made = [&aside, &state].map(|dir| dir.join(STORE_DIR).exists());
        match opened {
            0o700 => assert_eq!(
                (judged, made),
                (Ok(()), [true, false]),
                "{case}: the check reads the opened directory's mode"
            ),
            _ => {
                let refused = judged.unwrap_err();
                assert!(
                    refused.ends_with("the opened directory differs"),
                    "{case}: {refused}"
                );
                assert_eq!(
                    made,
                    [false, false],
                    "{case}: no store directory is created"
                );
            }
        }
        fs::remove_dir(&state).unwrap();
        fs::set_permissions(&aside, fs::Permissions::from_mode(0o700)).unwrap();
        fs::rename(&aside, &state).unwrap();
        drop(lock);
        remove(&state);
    }
}

/// `store_dir` judges the store directory it opened and not the directory under its name. A store directory open
/// to its group refuses though a private directory takes its name behind the open, and a private store directory
/// is admitted though a directory open to its group takes its name behind the open.
#[test]
fn a_store_directory_replaced_behind_its_open_is_judged_as_opened() {
    for (case, opened, placed) in [("admit-open", 0o750, 0o700), ("admit-shut", 0o700, 0o750)] {
        let state = state(case);
        let lock = lock(&state);
        let store = state.join(STORE_DIR);
        store_dir(&lock).map(drop).unwrap();
        fs::set_permissions(&store, fs::Permissions::from_mode(opened)).unwrap();
        let checked = identity(&store);
        let named = store.clone();
        let judged = behind_step(
            Admission::Store,
            move || drop(set_aside(&named, placed)),
            || {
                store_dir(&lock).map(|(dir, _)| {
                    let meta = dir.0.metadata().unwrap();
                    (meta.dev(), meta.ino())
                })
            },
        );
        assert_ne!(
            identity(&store),
            checked,
            "{case}: premise: another directory stands under the name"
        );
        match opened {
            0o700 => assert_eq!(
                judged,
                Ok(checked),
                "{case}: the returned directory is the one whose mode was checked"
            ),
            _ => {
                let refused = judged.unwrap_err();
                assert!(
                    refused.ends_with(&format!(
                        "is not a private directory of this user; {PRIVATE_STORE}"
                    )),
                    "{case}: {refused}"
                );
            }
        }
        fs::remove_dir(&store).unwrap();
        fs::rename(aside(&store), &store).unwrap();
        drop(lock);
        remove(&state);
    }
}

/// A failed sync of the state directory refuses the run ahead of any record: the sync is the first directory
/// step the run reaches, its error is the run's refusal, and the store directory holds no entry.
#[test]
fn a_failed_sync_of_the_state_directory_refuses_ahead_of_any_record() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script};
    let state = state("sync");
    let mut lock = lock(&state);
    let failed = sync_fault(&state);
    SCRIPT.set(Some(Script {
        outcomes: vec![(RecordStep::DirectorySync, failed)],
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let refused = volume_session(&mut lock, "vol-0a").map(|session| session.get());
    let reached = SCRIPT.take().expect("the script this case set").reached;
    assert_eq!(
        reached,
        [
            (RecordStep::DirectoryOpen, None),
            (RecordStep::DirectorySync, Some(failed))
        ],
        "the state directory's sync is the run's first step and its last"
    );
    let refused = refused.unwrap_err();
    assert!(
        refused.starts_with("soak store: ") && refused.contains("os error 5"),
        "{refused}"
    );
    assert_eq!(entries(&state.join(STORE_DIR)), Entries::new());
    drop(lock);
    remove(&state);
}

/// The second
/// directory sync of a first run follows the watermark's publication, the third its reload and the fourth the
/// first page's publication.
#[test]
fn a_failed_sync_behind_a_publication_refuses_with_the_watermark_in_place_and_a_record_s_name_removed()
 {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};
    let eio = "Input/output error (os error 5)";
    let renamed = (RecordStep::Rename, None);
    let replaced = (RecordStep::Unlink, None);
    let unlinked = Some(replaced);
    for (passed, ahead, behind, published, refusal) in [
        (
            1,
            renamed,
            None,
            vec!["watermark"],
            format!("soak watermark: {eio}"),
        ),
        (
            2,
            replaced,
            None,
            vec!["watermark"],
            format!("soak watermark: {eio}"),
        ),
        (
            3,
            renamed,
            unlinked,
            vec!["watermark"],
            format!("soak store: Unknown: STORE/page-1-0: {eio}"),
        ),
    ] {
        let state = state(&format!("sync-{passed}"));
        let mut lock = lock(&state);
        let mut outcomes = vec![(RecordStep::DirectorySync, Scripted::Pass); passed];
        outcomes.push((RecordStep::DirectorySync, Scripted::Errno(libc::EIO)));
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        let refused = volume_session(&mut lock, "vol-0a").map(|session| session.get());
        let script = SCRIPT.take().expect("the script this case set");
        assert_eq!(
            script.outcomes,
            [],
            "premise: the run reached each scripted sync"
        );
        let faulted = (RecordStep::DirectorySync, Some(Scripted::Errno(libc::EIO)));
        let mut last = vec![ahead, (RecordStep::DirectoryOpen, None), faulted];
        last.extend(behind);
        assert_eq!(
            script
                .reached
                .last_chunk::<4>()
                .map(|tail| &tail[4 - last.len()..]),
            Some(&last[..]),
            "{passed}: the run's last steps: a publication's faulted sync follows its rename, the reload's its unlink of the file it read, and a record's create unlinks its name behind its faulted sync"
        );
        let store = state.join(STORE_DIR);
        let refusal = refusal.replace("STORE", store.to_str().unwrap());
        assert_eq!(refused, Err(refusal), "{passed}");
        let standing = entries(&store);
        assert_eq!(
            standing.keys().map(|name| &**name).collect::<Vec<_>>(),
            published,
            "{passed}: the published watermark stands, a record's name is removed and no later record is written"
        );
        drop(lock);
        remove(&state);
    }
}

/// The fifth directory sync of a first run follows the shard record's publication. The run that fails it
/// removes `shard-1`, so the next run in the same boot republishes `shard-1` and syncs the directory before its
/// watermark marks the record.
#[test]
fn a_run_behind_a_shard_publication_whose_directory_sync_failed_publishes_the_record_again() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};
    let state = state("sync-shard-publication");
    let store = state.join(STORE_DIR);
    let mut lock = lock(&state);
    let mut outcomes = vec![(RecordStep::DirectorySync, Scripted::Pass); 4];
    outcomes.push((RecordStep::DirectorySync, Scripted::Errno(libc::EIO)));
    SCRIPT.set(Some(Script {
        outcomes,
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let failed = volume_session(&mut lock, "vol-0a").map(|session| session.get());
    let script = SCRIPT.take().expect("the script this case set");
    assert_eq!(
        script.outcomes,
        [],
        "premise: the run reached each scripted sync"
    );
    let shard = Shard::new(SHARD).unwrap();
    let marked = {
        let log = store.join("watermark");
        move || {
            let mark = FileLog::new(log.clone()).and_then(|log| log.load());
            mark.map(|mark| mark.shard_mark(shard).is_some())
                .map_err(|error| error.kind())
        }
    };
    let behind = (
        failed,
        entries(&store).into_keys().collect::<Vec<_>>(),
        marked(),
    );
    let record = store.join("shard-1");
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (steps, look) = (std::rc::Rc::clone(&seen), marked.clone());
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            steps.borrow_mut().push((step, record.exists(), look()));
        }),
    }));
    let next = volume_session(&mut lock, "vol-0a").map(|session| session.get());
    drop(SCRIPT.take());
    let published = {
        let seen = seen.borrow();
        let unmarked: Vec<_> = (seen.iter())
            .filter(|(_, _, marked)| *marked == Ok(false))
            .cloned()
            .collect();
        unmarked.last_chunk::<3>().cloned()
    };
    let after = (entries(&store).into_keys().collect::<Vec<_>>(), marked());
    drop(lock);
    remove(&state);
    assert_eq!(
        behind,
        (
            Err(unknown(&store)),
            vec!["page-1-0".to_owned(), "watermark".to_owned()],
            Ok(false)
        ),
        "the failed run's answer, the entries it leaves and whether the watermark marks the shard"
    );
    assert_eq!(
        published,
        Some([
            (RecordStep::Rename, false, Ok(false)),
            (RecordStep::DirectoryOpen, true, Ok(false)),
            (RecordStep::DirectorySync, true, Ok(false)),
        ]),
        "the next run's last record steps ahead of the mark, each with whether the shard record stands and \
         whether the watermark marks it: the publication's rename and directory sync precede the mark"
    );
    assert!(next.is_ok(), "the next run opens: {next:?}");
    assert_eq!(
        after,
        (
            vec![
                "page-1-0".to_owned(),
                "shard-1".to_owned(),
                "watermark".to_owned()
            ],
            Ok(true)
        ),
        "the next run's entries and its mark of the shard"
    );
}

/// The inode at a record's name ahead of each record step of `body`, and whether the watermark marks the shard then.
fn entry_steps<T>(
    record: &Path,
    marked: impl Fn() -> bool + 'static,
    body: impl FnOnce() -> T,
) -> (T, Vec<(RecordStep, Option<u64>, bool)>) {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (steps, name) = (std::rc::Rc::clone(&seen), record.to_owned());
    let observe = move |step| {
        let inode = fs::symlink_metadata(&name).ok().map(|entry| entry.ino());
        steps.borrow_mut().push((step, inode, marked()));
    };
    let (done, _) = scripted_run(&[], observe, body);
    (done, seen.take())
}

fn unknown(store: &Path) -> String {
    format!(
        "soak store: Unknown: {}: Input/output error (os error 5)",
        store.join("shard-1").display()
    )
}

/// Whether the entry that `steps` start from is replaced and a directory sync follows with the shard still unmarked.
/// Behind a failed directory sync only a changed entry is dirty again, so a sync ahead of the change proves nothing.
fn synced_again(first: u64, steps: &[(RecordStep, Option<u64>, bool)]) -> bool {
    let changed = |inode: &Option<u64>| inode.is_some_and(|inode| inode != first);
    (steps.iter()).any(|(step, inode, marked)| {
        *step == RecordStep::DirectorySync && changed(inode) && !marked
    })
}

#[test]
fn a_run_over_a_shard_name_that_outlived_a_failed_directory_sync_syncs_a_new_entry_ahead_of_its_mark()
 {
    let state = state("sync-name-stands");
    let store = state.join(STORE_DIR);
    let mut lock = lock(&state);
    let mut outcomes = vec![(RecordStep::DirectorySync, Scripted::Pass); 4];
    outcomes.push((RecordStep::DirectorySync, Scripted::Errno(libc::EIO)));
    outcomes.push((RecordStep::Unlink, Scripted::Pass));
    outcomes.push((RecordStep::Unlink, Scripted::Errno(libc::EIO)));
    let (failed, _) = scripted_run(
        &outcomes,
        |_| {},
        || volume_session(&mut lock, "vol-0a").map(|session| session.get()),
    );
    let shard = Shard::new(SHARD).unwrap();
    let log = store.join("watermark");
    let marked = move || {
        let mark = FileLog::new(log.clone()).and_then(|log| log.load());
        mark.is_ok_and(|mark| mark.shard_mark(shard).is_some())
    };
    let record = store.join("shard-1");
    let (left, first) = (marked(), fs::metadata(&record).unwrap().ino());
    let attempts = shard_record(&state).attempts;
    let (next, steps) = entry_steps(&record, marked.clone(), || {
        volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get())
    });
    let after = (marked(), shard_record(&state).attempts);
    let again = volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get());
    drop(lock);
    remove(&state);
    assert_eq!(
        (failed, left, attempts),
        (Err(unknown(&store)), false, 0),
        "premise: the first run's directory sync and its unlink failed, and the shard record stands unmarked"
    );
    assert_eq!(
        (synced_again(first, &steps), next, after, again),
        (true, Ok(2), (true, 1), Ok(4)),
        "(whether the next run syncs a new entry of the shard record ahead of its mark; its session; the mark \
         and the record's attempts behind it; the session of the run behind that): steps {steps:?}"
    );
}

#[test]
fn a_store_over_a_name_that_another_key_s_failed_sync_refused_syncs_a_new_entry_ahead_of_its_first_use()
 {
    let key = |shard| Key::Shard(Shard::new(shard).unwrap());
    let mut seen = Vec::new();
    for exact in [false, true] {
        let state = state(&format!("sync-other-names-{exact}"));
        let (staged, record) = (
            state.join(format!("shard-2{}", crate::bind::STAGING_SUFFIX)),
            state.join("shard-2"),
        );
        let (from, to, mut cut) = (staged, record.clone(), true);
        let outcomes = [
            (RecordStep::Rename, Scripted::Errno(libc::EIO)),
            (RecordStep::DirectorySync, Scripted::Errno(libc::EIO)),
        ];
        let observe = move |step| {
            if step == RecordStep::Rename && std::mem::take(&mut cut) {
                fs::rename(&from, &to).unwrap();
            }
        };
        let open = || LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let (made, _) = scripted_run(&outcomes, observe, || {
            let mut store = open();
            [2, 1].map(|shard| store.write(&key(shard), &Write::Create(b"one".to_vec())))
        });
        assert_eq!(
            made,
            [Outcome::Unknown; 2],
            "premise: the create of shard 2 ends ahead of its sync, and that of shard 1 at its failed sync"
        );
        let first = fs::metadata(&record).unwrap().ino();
        let mut store = open();
        let (used, steps) = entry_steps(
            &record,
            || false,
            || match exact {
                false => format!(
                    "{:?}",
                    store.read(&key(2)).map(|item| item.map(|item| item.value))
                ),
                true => {
                    let write = Write::Exact {
                        expect: Version::FIRST,
                        value: b"two".to_vec(),
                    };
                    format!("{:?}", store.write(&key(2), &write))
                }
            },
        );
        let held = store.load(&key(2)).unwrap().unwrap();
        let names = names(&state);
        drop(store);
        remove(&state);
        seen.push((
            synced_again(first, &steps),
            used,
            (held.version.get(), held.value),
            names,
        ));
    }
    let stands = || vec!["shard-2".to_owned()];
    assert_eq!(
        seen,
        [
            (
                true,
                format!("{:?}", Ok::<_, Unavailable>(Some(b"one".to_vec()))),
                (1, b"one".to_vec()),
                stands()
            ),
            (
                true,
                format!("{:?}", Outcome::Committed(Version::FIRST.next().unwrap())),
                (2, b"two".to_vec()),
                stands()
            ),
        ],
        "a later store value's first read or exact write of the key: (whether it syncs a new entry of the \
         record; its answer; the record behind it; the directory's names)"
    );
}

#[test]
fn a_store_whose_staging_name_another_file_takes_at_the_renewal_s_exchange_keeps_the_record_it_read()
 {
    let state = state("renewal-staging-taken");
    let key = Key::Shard(Shard::new(1).unwrap());
    let open = || LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let made = open().write(&key, &Write::Create(b"ours".to_vec()));
    assert_eq!(made, Outcome::Committed(Version::FIRST), "premise");
    let (record, staging) = (state.join("shard-1"), state.join("shard-1.tmp"));
    let stood = fs::metadata(&record).unwrap().ino();
    let foreign = state.join("foreign");
    fs::write(&foreign, b"another party's file").unwrap();
    let taken = fs::metadata(&foreign).unwrap().ino();
    let (from, to, mut once) = (foreign, staging.clone(), true);
    let observe = move |step| {
        if step == RecordStep::Exchange && std::mem::take(&mut once) {
            fs::rename(&from, &to).unwrap();
        }
    };
    let mut store = open();
    let (read, _) = scripted_run(&[], observe, || store.read(&key).map(drop));
    drop(store);
    let left = [&record, &staging].map(|at| fs::metadata(at).ok().map(|meta| meta.ino()));
    let held = open().load(&key).unwrap().map(|item| item.value);
    remove(&state);
    assert_eq!(
        (read, left, held),
        (
            Err(Unavailable),
            [Some(stood), Some(taken)],
            Some(b"ours".to_vec())
        ),
        "(the read; the inodes at the record's name and at the staging name; the record a later store loads)"
    );
}

#[test]
fn a_store_value_syncs_a_new_entry_of_a_record_above_its_first_version_ahead_of_its_first_use() {
    let key = Key::Shard(Shard::new(1).unwrap());
    let exact = |expect: u64| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: format!("value {}", expect + 1).into_bytes(),
    };
    let mut seen = Vec::new();
    for (version, write) in [(2, false), (2, true), (3, false), (3, true)] {
        let state = state(&format!("renewal-version-{version}-{write}"));
        let record = state.join("shard-1");
        let open = || LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let mut earlier = open();
        earlier.write(&key, &Write::Create(b"value 1".to_vec()));
        for expect in 1..version {
            let written = earlier.write(&key, &exact(expect));
            assert_eq!(
                written,
                Outcome::Committed(Version::new(expect + 1).unwrap()),
                "premise"
            );
        }
        drop(earlier);
        let first = File::open(&record).unwrap();
        let bytes = fs::read(&record).unwrap();
        let mut store = open();
        let (used, steps) = entry_steps(
            &record,
            || false,
            || match write {
                false => store.read(&key).is_ok_and(|item| item.is_some()),
                true => matches!(store.write(&key, &exact(version)), Outcome::Committed(_)),
            },
        );
        let kept = fs::read(&record).unwrap() == bytes;
        drop(store);
        let held = open().load(&key).unwrap().unwrap();
        let names = names(&state);
        let stood = first.metadata().unwrap().ino();
        remove(&state);
        seen.push((
            (used, synced_again(stood, &steps), kept),
            (held.version.get(), String::from_utf8(held.value).unwrap()),
            names,
        ));
    }
    let row = |write: bool, version: u64| {
        let held = (version, format!("value {version}"));
        ((true, true, !write), held, vec!["shard-1".to_owned()])
    };
    assert_eq!(
        seen,
        [row(false, 2), row(true, 3), row(false, 3), row(true, 4)],
        "a later store value's first read or exact write of a record at version 2 or 3: ((whether it succeeds, \
         whether it syncs a new entry of the record, whether the file keeps its bytes); the record behind it; \
         the directory's names)"
    );
}

#[test]
fn a_renewal_refuses_a_record_file_whose_record_changed_behind_the_read_that_validated_it() {
    fn put(record: &Path, slot: &[u8]) {
        let file = OpenOptions::new().write(true).open(record).unwrap();
        file.write_all_at(slot, 0).unwrap();
    }
    let key = Key::Shard(Shard::new(1).unwrap());
    let exact = |expect: u64, value: &[u8]| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: value.to_vec(),
    };
    let committed = |version: u64| Outcome::Committed(Version::new(version).unwrap());
    let mut seen = Vec::new();
    for (current, write) in [(true, false), (true, true), (false, false), (false, true)] {
        let state = state(&format!("renewal-changed-{current}-{write}"));
        let record = state.join("shard-1");
        let open = || LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let mut earlier = open();
        let made = earlier.write(&key, &Write::Create(b"one".to_vec()));
        let first = fs::read(&record).unwrap();
        let raised = [(1, &b"two"[..]), (2, b"three")]
            .map(|(expect, value)| earlier.write(&key, &exact(expect, value)));
        drop(earlier);
        assert_eq!(
            (made, raised),
            (committed(1), [committed(2), committed(3)]),
            "premise: version 3 stands in the first slot beside version 2 in the second"
        );
        let third = fs::read(&record).unwrap()[..SLOT_HEAD + 5].to_vec();
        let (version, change) = match current {
            true => (3, first),
            false => {
                put(&record, &first);
                (2, third)
            }
        };
        let mut left = fs::read(&record).unwrap();
        left[..change.len()].copy_from_slice(&change);
        let stood = fs::metadata(&record).unwrap().ino();
        let at = record.clone();
        let hook: Box<dyn FnOnce()> = Box::new(move || put(&at, &change));
        let mut store = open();
        let call = |store: &mut LocalStore| match write {
            false => format!("{:?}", store.read(&key)),
            true => format!("{:?}", store.write(&key, &exact(version, b"next"))),
        };
        match write {
            false => HEADED.set(Some((SECOND, hook))),
            true => LOADED.set(Some(hook)),
        }
        let refused = call(&mut store);
        let changed = HEADED.take().is_none() && LOADED.take().is_none();
        let unpublished = fs::metadata(&record).unwrap().ino() == stood
            && fs::read(&record).unwrap() == left
            && names(&state) == ["shard-1"];
        let again = call(&mut store);
        drop(store);
        let held = open().load(&key).unwrap().unwrap();
        remove(&state);
        assert!(
            changed,
            "premise: the first slot changed inside the first call, ahead of the renewal's read"
        );
        let held = (held.version.get(), String::from_utf8(held.value).unwrap());
        seen.push((refused, unpublished, again, held));
    }
    let row = |refused: &str, again: &str, version: u64, value: &str| {
        let held = (version, value.to_owned());
        (refused.to_owned(), true, again.to_owned(), held)
    };
    let unavailable = format!("{:?}", Err::<Option<Item>, _>(Unavailable));
    let read = |version: u64, value: &[u8]| {
        let item = Item {
            version: Version::new(version).unwrap(),
            value: value.to_vec(),
        };
        format!("{:?}", Ok::<_, Unavailable>(Some(item)))
    };
    let unsent = format!("{:?}", Outcome::NotCommitted(Refusal::Unsent));
    let condition = format!("{:?}", Outcome::NotCommitted(Refusal::Condition));
    assert_eq!(
        seen,
        [
            row(&unavailable, &read(2, b"two"), 2, "two"),
            row(&unsent, &condition, 2, "two"),
            row(&unavailable, &read(3, b"three"), 3, "three"),
            row(&unsent, &condition, 3, "three"),
        ],
        "a later store value's first read and first exact write of a record whose first slot takes other \
         bytes ahead of the renewal's read, in a write behind the selecting read and in a read at the head \
         of the second slot, behind that read's pass over the first: the current slot of version 3 its \
         bytes of version 1, and then the other slot under version 2 a slot of version 3: (the call; \
         whether the record's name keeps its file with the bytes the change left and no staging entry \
         stands; the same call again; the record a later store value loads)"
    );
}

#[test]
fn a_renewal_compares_the_slot_the_version_and_the_value_and_publishes_the_bytes_that_it_compared()
{
    let key = Key::Shard(Shard::new(1).unwrap());
    let item = |version: u64, value: &[u8]| Item {
        version: Version::new(version).unwrap(),
        value: value.to_vec(),
    };
    let exact = |expect: u64, value: &[u8]| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: value.to_vec(),
    };
    let value = SLOT_HEAD as u64;
    let moved = vec![
        (SECOND, slot(SECOND, &item(3, b"three"))),
        (0, slot(0, &item(1, b"one"))),
    ];
    let torn = vec![(value, b"T".to_vec()), (SECOND + value, b"T".to_vec())];
    let rows = [
        ("value", false, vec![(0, slot(0, &item(3, b"other")))]),
        ("version", false, vec![(0, slot(0, &item(4, b"three")))]),
        ("slot", false, moved),
        ("no-record", false, torn),
        ("behind", true, vec![(0, slot(0, &item(1, b"one")))]),
    ];
    let mut seen = Vec::new();
    for (part, behind, places) in rows {
        let state = state(&format!("renewal-part-{part}"));
        let record = state.join("shard-1");
        let open = || LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let mut earlier = open();
        let made = [
            earlier.write(&key, &Write::Create(b"one".to_vec())),
            earlier.write(&key, &exact(1, b"two")),
            earlier.write(&key, &exact(2, b"three")),
        ];
        drop(earlier);
        let committed = |version: u64| Outcome::Committed(Version::new(version).unwrap());
        assert_eq!(
            made,
            [1, 2, 3].map(committed),
            "premise: version 3 in the first slot beside version 2 in the second"
        );
        let before = fs::read(&record).unwrap();
        let mut left = before.clone();
        for (at, bytes) in &places {
            let at = usize::try_from(*at).unwrap();
            left.resize(left.len().max(at + bytes.len()), 0);
            left[at..at + bytes.len()].copy_from_slice(bytes);
        }
        let stood = fs::metadata(&record).unwrap().ino();
        let at = record.clone();
        let change: Box<dyn FnOnce()> = Box::new(move || {
            let file = OpenOptions::new().write(true).open(&at).unwrap();
            for (place, bytes) in &places {
                file.write_all_at(bytes, *place).unwrap();
            }
        });
        let hook: Box<dyn FnOnce()> = match behind {
            false => change,
            true => Box::new(move || HEADED.set(Some((SECOND, change)))),
        };
        HEADED.set(Some((SECOND, hook)));
        let mut store = open();
        let read = format!("{:?}", store.read(&key));
        let changed = HEADED.take().is_none();
        let kept = fs::metadata(&record).unwrap().ino() == stood;
        let bytes = fs::read(&record).unwrap();
        drop(store);
        remove(&state);
        assert!(
            changed,
            "premise ({part}): the file changed inside the read"
        );
        seen.push((part, read, kept, bytes == left, bytes == before));
    }
    let unavailable = format!("{:?}", Err::<Option<Item>, _>(Unavailable));
    let three = format!("{:?}", Ok::<_, Unavailable>(Some(item(3, b"three"))));
    let refused = |part| (part, unavailable.clone(), true, true, false);
    assert_eq!(
        seen,
        [
            refused("value"),
            refused("version"),
            refused("slot"),
            refused("no-record"),
            ("behind", three, false, false, true),
        ],
        "(the part that changes; the read; whether the name keeps its file, holds the changed bytes, holds \
         the bytes ahead of the change). A renewal that compares the slot alone publishes the first two \
         rows' change, one that compares the version and the value alone the third row's, and one that \
         validates one read of the file and publishes another the fifth row's"
    );
}

#[test]
fn a_renewal_refused_for_a_changed_record_file_leaves_a_staging_copy_of_the_validated_record() {
    let state = state("renewal-refused-staging");
    let key = Key::Shard(Shard::new(1).unwrap());
    let (record, staging) = (state.join("shard-1"), state.join("shard-1.tmp"));
    let open = || LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let exact = |expect: u64, value: &[u8]| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: value.to_vec(),
    };
    let second = Version::FIRST.next().unwrap();
    let mut earlier = open();
    let made = [
        earlier.write(&key, &Write::Create(b"one".to_vec())),
        earlier.write(&key, &exact(1, b"two")),
    ];
    drop(earlier);
    assert_eq!(
        made,
        [Version::FIRST, second].map(Outcome::Committed),
        "premise: version 2 stands in the second slot"
    );
    let copy = fs::read(&record).unwrap();
    staged(&staging, &copy);
    let kept = fs::metadata(&staging).unwrap().ino();
    let cut = record.clone();
    LOADED.set(Some(Box::new(move || {
        let file = OpenOptions::new().write(true).open(&cut).unwrap();
        file.set_len((SLOT_HEAD + 3) as u64).unwrap();
    })));
    let mut store = open();
    let written = store.write(&key, &exact(2, b"next"));
    let ran = LOADED.take().is_none();
    drop(store);
    let stands = fs::metadata(&staging).ok().map(|meta| meta.ino()) == Some(kept)
        && fs::read(&staging).unwrap() == copy;
    let names = names(&state);
    remove(&state);
    assert!(
        ran,
        "premise: the record file was cut behind the write's selection"
    );
    assert_eq!(
        (written, stands, names),
        (
            Outcome::NotCommitted(Refusal::Unsent),
            true,
            vec!["shard-1".to_owned(), "shard-1.tmp".to_owned()]
        ),
        "an exact write whose record file is cut to its first slot behind the selection, beside a staging \
         entry that holds the validated record: (the write; whether the staging entry stands with its \
         bytes; the directory's names). A renewal that clears the staging name ahead of its check removes \
         the entry"
    );
}

#[test]
fn a_renewal_that_fails_or_stops_at_any_of_its_steps_leaves_the_record_to_a_later_use() {
    use RecordStep::{Create, DirectoryOpen, DirectorySync, Exchange, FileSync, Link, Probe};
    use RecordStep::{Rename, Unlink, Write as Bytes};
    let key = |shard| Key::Shard(Shard::new(shard).unwrap());
    let create = |value: &[u8]| Write::Create(value.to_vec());
    let exact = |expect: u64, value: &[u8]| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: value.to_vec(),
    };
    let steps = [
        Create,
        Bytes,
        FileSync,
        Link,
        Exchange,
        Probe,
        Unlink,
        DirectoryOpen,
        DirectorySync,
    ];
    let uses = [(false, false), (false, true), (true, false), (true, true)];
    let mut wrong = Vec::new();
    for (step, (stops, writes)) in (steps.iter()).flat_map(|step| uses.map(|way| (*step, way))) {
        let state = state(&format!("renewal-at-{step:?}-{stops}-{writes}"));
        let (record, pending) = (state.join("shard-1"), state.join("shard-2"));
        let open = || LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let mut earlier = open();
        let made = [create(b"one"), exact(1, b"two")].map(|write| earlier.write(&key(1), &write));
        assert!(
            made.iter()
                .all(|made| matches!(made, Outcome::Committed(_))),
            "premise"
        );
        drop(earlier);
        let bytes = fs::read(&record).unwrap();
        let mut store = open();
        let (from, to, mut cut) = (state.join("shard-2.tmp"), pending, true);
        let observe = move |step| {
            if step == Rename && std::mem::take(&mut cut) {
                fs::rename(&from, &to).unwrap();
            }
        };
        let fault = [(Rename, Scripted::Errno(libc::EIO))];
        let (unknown, _) =
            scripted_run(&fault, observe, || store.write(&key(2), &create(b"other")));
        assert_eq!(
            unknown,
            Outcome::Unknown,
            "premise: a create waits for a directory sync"
        );
        let overwritten = std::rc::Rc::new(std::cell::Cell::new(false));
        let heard = std::rc::Rc::clone(&overwritten);
        SLOT_STEPS.set(Some(Box::new(move |_, step| {
            heard.set(heard.get() || matches!(step, SlotStep::Write { .. }));
            Ok(())
        })));
        let used = |store: &mut LocalStore| match writes {
            false => store.read(&key(1)).is_ok(),
            true => {
                store.write(&key(1), &exact(2, b"three")) != Outcome::NotCommitted(Refusal::Unsent)
            }
        };
        let behind = match stops {
            true => {
                let stop = move |at| {
                    if at == step {
                        std::panic::panic_any("the renewal stops here");
                    }
                };
                let run = || scripted_run(&[], stop, || used(&mut store));
                let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
                drop(crate::bind::record_step::SCRIPT.take());
                (stopped.is_err(), overwritten.get(), true, true)
            }
            false => {
                let fails = match step {
                    DirectorySync => sync_fault(&state),
                    _ => Scripted::Errno(libc::EIO),
                };
                let (done, _) = scripted_run(&[(step, fails)], |_| {}, || used(&mut store));
                let early = overwritten.get();
                let other = store.read(&key(2)).is_ok() != (step == DirectorySync);
                (
                    !done,
                    early,
                    other,
                    used(&mut store) != (step == DirectorySync),
                )
            }
        };
        drop(SLOT_STEPS.take());
        drop(store);
        let raised = writes && !stops && step != DirectorySync;
        let next = Item {
            version: Version::new(3).unwrap(),
            value: b"three".to_vec(),
        };
        let mut wanted = bytes.clone();
        if raised {
            let slot = slot(0, &next);
            wanted[..slot.len()].copy_from_slice(&slot);
        }
        let kept = fs::read(&record).unwrap() == wanted;
        let mut later = open();
        let read = later.read(&key(1)).unwrap().map(|item| item.version.get());
        let held = read == Some(2 + u64::from(raised));
        let left = names(&state) == ["shard-1", "shard-2"];
        drop(later);
        remove(&state);
        let seen = (behind, kept, held, left);
        if seen != ((true, false, true, true), true, true, true) {
            wrong.push((step, stops, writes, seen));
        }
    }
    assert_eq!(
        wrong,
        [],
        "each step that fails or ends the run, in a first read or a first exact write of a record at version 2, \
         with a create of another key waiting for a directory sync: ((the use fails or stops, a slot was \
         written ahead of that, a failed directory sync alone refuses the waiting key, and the record at its \
         next use), the record file holds the bytes it held, with the third version in its first slot where the retry commits, \
         a later store value reads the record, no staging entry \
         is left)"
    );
}

#[test]
fn a_replaced_file_that_a_stopped_renewal_left_at_the_staging_name_blocks_no_later_renewal() {
    let key = Key::Shard(Shard::new(1).unwrap());
    let mut seen = Vec::new();
    for (what, left) in [
        ("stopped", None),
        ("failed", None),
        ("other", Some(b"theirs")),
    ] {
        let state = state(&format!("renewal-left-{what}"));
        let open = || LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let made = open().write(&key, &Write::Create(b"ours".to_vec()));
        assert_eq!(made, Outcome::Committed(Version::FIRST), "premise");
        let (record, staging) = (state.join("shard-1"), state.join("shard-1.tmp"));
        let torn = |path: &Path| {
            let file = OpenOptions::new().write(true).open(path).unwrap();
            file.write_all_at(&[0x5a; 64], SECOND).unwrap();
        };
        torn(&record);
        let fault = [(RecordStep::Unlink, Scripted::Errno(libc::EIO))];
        match left {
            Some(value) => {
                let item = Item {
                    version: Version::FIRST,
                    value: value.to_vec(),
                };
                staged(&staging, &slot(0, &item));
                torn(&staging);
            }
            None if what == "failed" => {
                let mut store = open();
                let (read, _) = scripted_run(&fault, |_| {}, || store.read(&key).map(drop));
                assert_eq!(
                    read,
                    Err(Unavailable),
                    "premise: the renewal's unlink failed"
                );
            }
            None => {
                let stop = |step| {
                    if step == RecordStep::Unlink {
                        std::panic::panic_any("the renewal stops ahead of its unlink");
                    }
                };
                let run = || scripted_run(&[], stop, || open().read(&key).map(drop));
                let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
                assert!(stopped.is_err(), "premise: the renewal stopped");
                drop(crate::bind::record_step::SCRIPT.take());
            }
        }
        let stood = fs::metadata(&staging).unwrap().ino();
        let mut store = open();
        let kept = store.swept().len();
        let read = store.read(&key).map(|item| item.map(|item| item.value));
        let exact = Write::Exact {
            expect: Version::FIRST,
            value: b"next".to_vec(),
        };
        let written = store.write(&key, &exact);
        drop(store);
        let stands = fs::metadata(&staging).ok().map(|meta| meta.ino()) == Some(stood);
        let held = open().load(&key).unwrap().map(|item| item.value);
        remove(&state);
        seen.push((what, kept, read, written, stands, held));
    }
    let second = Outcome::Committed(Version::FIRST.next().unwrap());
    let cleared = |what| {
        let (ours, next) = (Some(b"ours".to_vec()), Some(b"next".to_vec()));
        (what, 1, Ok(ours), second, false, next)
    };
    assert_eq!(
        seen,
        [
            cleared("stopped"),
            cleared("failed"),
            (
                "other",
                1,
                Err(Unavailable),
                Outcome::NotCommitted(Refusal::Unsent),
                true,
                Some(b"ours".to_vec())
            ),
        ],
        "a staging entry that a stop ahead of the unlink left, that a failed unlink left, and that holds \
         another value: (the entries the open's sweep keeps; a later store value's read and exact write; \
         whether the staging entry stands; the record behind them)"
    );
}

#[test]
fn a_run_over_the_empty_store_directory_of_a_failed_state_sync_syncs_a_new_entry_of_it() {
    let state = state("sync-store-directory");
    let store = state.join(STORE_DIR);
    let mut lock = lock(&state);
    let fault = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let (failed, _) = scripted_run(
        &fault,
        |_| {},
        || volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get()),
    );
    let first = File::open(&store).unwrap();
    let left = names(&store);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
    let (synced, name) = (std::rc::Rc::clone(&seen), store.clone());
    let observe = move |step| {
        if step == RecordStep::DirectorySync {
            let held = first.metadata().unwrap();
            let entry = fs::symlink_metadata(&name).ok();
            let changed = entry.is_some_and(|entry| entry.ino() != held.ino());
            synced.borrow_mut().get_or_insert((held.nlink(), changed));
        }
    };
    let mut run = || volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get());
    let (next, _) = scripted_run(&[], observe, &mut run);
    let stands = identity(&store);
    let later = (run(), identity(&store) == stands);
    drop(lock);
    remove(&state);
    assert_eq!(
        (failed, left),
        (
            Err("soak store: Input/output error (os error 5)".to_owned()),
            Vec::<String>::new()
        ),
        "premise: the first run's sync of the state directory failed and left an empty store directory"
    );
    assert_eq!(
        (seen.take(), next, later),
        (Some((0, true)), Ok(2), (Ok(4), true)),
        "(at the next run's first directory sync, the links of the directory the first run made and whether \
         another directory stands at the store's name; that run's session; a later run's session, and whether \
         the store directory it finds with records stays)"
    );
}

#[test]
fn an_empty_store_directory_that_a_live_store_value_holds_is_not_made_again() {
    let state = state("empty-held");
    let lock = lock(&state);
    let store = state.join(STORE_DIR);
    let (dir, own) = store_dir(&lock).unwrap();
    let live = LocalStore::over(dir, own).unwrap();
    let stands = identity(&store);
    let found = store_dir(&lock).map(drop);
    let kept = identity(&store) == stands;
    drop(live);
    drop(lock);
    remove(&state);
    assert_eq!(
        (found, kept),
        (Ok(()), true),
        "(a second admission of the directory; whether the live store value's directory stands at its name)"
    );
}

#[test]
fn a_watermark_that_takes_the_log_s_name_behind_a_first_run_s_look_stands_and_no_shard_is_created()
{
    let mut seen = Vec::new();
    for shared in [false, true] {
        let state = state(&format!("seed-taken-{shared}"));
        let store = state.join(STORE_DIR);
        let mut lock = lock(&state);
        volume_session(&mut lock, "vol-0a").unwrap();
        let (log, restored) = (store.join("watermark"), state.join("restored"));
        fs::rename(&log, &restored).unwrap();
        for name in names(&store) {
            fs::remove_file(store.join(name)).unwrap();
        }
        let live = shared.then(|| {
            let (live, _) = gated_client(&lock).unwrap();
            fs::remove_file(&log).unwrap();
            live
        });
        let (marked, bytes) = (
            fs::metadata(&restored).unwrap().ino(),
            fs::read(&restored).unwrap(),
        );
        let (from, to, mut once) = (restored, log.clone(), true);
        let observe = move |step| {
            if step == RecordStep::Create && std::mem::take(&mut once) {
                fs::rename(&from, &to).unwrap();
            }
        };
        let (run, _) = scripted_run(&[], observe, || match shared {
            true => gated_client(&lock).map(drop),
            false => volume_session(&mut lock, "vol-0a").map(drop),
        });
        let stands =
            fs::metadata(&log).unwrap().ino() == marked && fs::read(&log).unwrap() == bytes;
        let left = names(&store);
        drop(live);
        drop(lock);
        remove(&state);
        seen.push((run, stands, left));
    }
    let taken =
        "soak watermark: the record's name is taken, and the entry under it stands as it stood";
    let refused = || (Err(taken.to_owned()), true, vec!["watermark".to_owned()]);
    assert_eq!(
        seen,
        [refused(), refused()],
        "a run of its own, and a join of a live store value whose marks are empty: (the open; whether the \
         watermark that took the name keeps its inode and its bytes; the store's entries)"
    );
}

#[test]
fn a_store_that_publishes_a_record_again_leaves_a_file_that_took_its_name_and_no_file_of_its_own() {
    let state = state("renewal-taken");
    let key = |shard| Key::Shard(Shard::new(shard).unwrap());
    let open = || LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let create = |value: &[u8]| Write::Create(value.to_vec());
    let mut made = open();
    let written = [(1, &b"ours"[..]), (2, b"theirs")];
    let written = written.map(|(shard, value)| made.write(&key(shard), &create(value)));
    assert_eq!(written, [Outcome::Committed(Version::FIRST); 2], "premise");
    drop(made);
    let (record, theirs) = (state.join("shard-1"), state.join("shard-2"));
    let taken = fs::metadata(&theirs).unwrap().ino();
    let (from, to, mut once) = (theirs, record.clone(), true);
    let observe = move |step| {
        if step == RecordStep::Exchange && std::mem::take(&mut once) {
            fs::rename(&from, &to).unwrap();
        }
    };
    let mut store = open();
    let (read, _) = scripted_run(&[], observe, || store.read(&key(1)).map(drop));
    let stands = fs::metadata(&record).unwrap().ino() == taken;
    let held = store.load(&key(1)).unwrap().map(|item| item.value);
    let names = names(&state);
    drop(store);
    remove(&state);
    assert_eq!(
        (read, stands, held, names),
        (
            Err(Unavailable),
            true,
            Some(b"theirs".to_vec()),
            vec!["shard-1".to_owned()]
        ),
        "(the read; whether the file that took the name behind the read's look stands there, by its inode; \
         the record it holds; the directory's names)"
    );
}

#[test]
fn a_store_whose_renewal_of_a_record_ends_at_a_failed_directory_sync_refuses_the_key_and_the_next_store_takes_it()
 {
    let state = state("renewal-unsynced");
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let open = || LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let made = open().write(&key, &Write::Create(b"one".to_vec()));
    assert_eq!(made, Outcome::Committed(Version::FIRST), "premise");
    let fault = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let value = |item: Option<Item>| item.map(|item| item.value);
    let mut store = open();
    let (failed, _) = scripted_run(&fault, |_| {}, || store.read(&key).map(value));
    let refused = store.read(&key).map(value);
    drop(store);
    let next = open().read(&key).map(value);
    let names = names(&state);
    remove(&state);
    assert_eq!(
        (failed, refused, next, names),
        (
            Err(Unavailable),
            Err(Unavailable),
            Ok(Some(b"one".to_vec())),
            vec!["shard-1".to_owned()]
        ),
        "(the read whose directory sync failed; a later read of the same store value; the next store value's \
         read; the directory's names)"
    );
}

/// `HeldDir::at` admits each name the store builds and panics on a name that is not one plain path component,
/// which would lead out of the held directory or name the directory itself.
#[test]
fn a_held_directory_names_one_plain_component() {
    let state = state("names");
    let dir = HeldDir::open(&state).unwrap();
    for name in [
        "soak-store",
        "watermark",
        "shard-1",
        "page-1-0",
        "volume-vol-0a",
    ] {
        let path = dir.at(name);
        assert_eq!(
            (
                path.file_name(),
                path.parent()
                    .map(|held| held.starts_with("/proc/thread-self/fd"))
            ),
            (Some(name.as_ref()), Some(true)),
            "{name}"
        );
    }
    for name in ["", ".", "..", "/x", "../x", "a/b", "a\0b"] {
        let named = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dir.at(name)));
        assert!(named.is_err(), "{name:?} names no entry");
    }
    remove(&state);
}

/// Writes to Linux character device 1:7 fail with `ENOSPC`.
fn full_device(path: &str) -> Option<File> {
    use std::os::unix::fs::FileTypeExt;
    let file = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    let full = meta.file_type().is_char_device() && meta.rdev() == libc::makedev(1, 7);
    full.then_some(file)
}

/// `draw` panics with `RecordsRefused` on a shard decode failure even if standard error rejects writes. When standard
/// error accepts writes, `draw` reports the codec refusal there.
#[test]
fn a_draw_over_a_damaged_record_panics_with_its_records_refusal_whatever_standard_error_takes() {
    use std::io::{Read, Seek};
    use std::os::fd::AsFd;
    let id = "soak::store::tests::a_draw_over_a_damaged_record_panics_with_its_records_refusal_whatever_standard_error_takes";
    crate::exact_child::run(id, std::time::Duration::from_secs(60), || {
        assert!(
            full_device("/dev/null").is_none(),
            "the device check refuses another character device"
        );
        let full = full_device("/dev/full").expect("/dev/full is the full device");
        let state = state("draw-full");
        let mut lock = lock(&state);
        let mappings = crate::bind::mappings_tests::sample(None);
        mappings
            .write_in(lock.directory(), std::ffi::OsStr::new("mappings"))
            .unwrap();
        let volume = mappings.nvme.expect("the sample binds a volume").volume;
        volume_session(&mut lock, &volume).unwrap();
        rewrite_shard(&lock, |value| {
            ShardRecord::decode(value).expect("the store's shard record decodes");
            let damaged = zero_owner(value);
            assert!(
                ShardRecord::decode(&damaged).is_err(),
                "the codec refuses it"
            );
            damaged
        });
        let mut drawn = |target| {
            let drawn = crate::exact_child::on_standard_error(target, || {
                draw(&mut lock, crate::storage::gate_fixture::own())
            });
            let payload = drawn.err().expect("the draw over a damaged record panics");
            assert!(
                payload.is::<RecordsRefused>(),
                "the payload is the records refusal, not {:?}",
                payload.downcast_ref::<String>()
            );
        };
        drawn(full.as_fd());
        let mut taken = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(state.join("standard-error"))
            .unwrap();
        drawn(taken.as_fd());
        let mut text = String::new();
        taken.rewind().unwrap();
        taken.read_to_string(&mut text).unwrap();
        assert!(text.contains("(Field)"), "{text}");
        drop(lock);
        remove(&state);
    });
}

#[test]
fn the_soak_store_refuses_a_binding_that_breaks_several_rules_by_the_first_of_kind_volume_id_identity_namespace_geometry()
 {
    let sample = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    let rows = [
        (
            NvmeBinding {
                pci: (0x1d0f, 0xcd01),
                volume: "not-a-volume".into(),
                ..sample.clone()
            },
            "the mappings record kind ebs, which the driver does not attach",
        ),
        (
            NvmeBinding {
                volume: "not-a-volume".into(),
                serial: "vol0fedcba9876543210".into(),
                ..sample.clone()
            },
            "soak store: the mappings' volume ID",
        ),
        (
            NvmeBinding {
                serial: "vol0fedcba9876543210".into(),
                nsid: 0,
                ..sample.clone()
            },
            "the mappings record kind ebs with serial \"vol0fedcba9876543210\", whose identity row the driver refuses for volume vol-0123456789abcdef0",
        ),
        (
            NvmeBinding {
                nsid: 0,
                sector_size: 0,
                ..sample.clone()
            },
            "the mappings record namespace ID 0x0, which names no single namespace",
        ),
        (
            NvmeBinding {
                sector_size: 0,
                ..sample.clone()
            },
            "the mappings record sector size 0 and capacity 68719476736, which no attach accepts",
        ),
    ];
    for (binding, text) in rows {
        assert_eq!(
            attachable(&binding).map(|_| ()),
            Err(text.to_owned()),
            "{binding:?}"
        );
    }
    assert!(attachable(&sample).is_ok(), "control: the sample attaches");
}

const NO_LOCK: i32 = 20;
const SAME_MOUNT_REFUSED: i32 = 21;
const NO_STORE_DIRECTORY: i32 = 22;
const TMPFS_ADMITTED: i32 = 23;
const BIND_ADMITTED: i32 = 24;
const OTHER_REFUSAL: i32 = 25;
const ONE_MOUNT: i32 = 26;
const SECOND_MOUNT_REFUSED: i32 = 27;
const STORE_ON_THE_PATHS_MOUNT: i32 = 28;
const SPLIT_VIEW_ADMITTED: i32 = 29;
const STORE_STANDS: i32 = 30;
const NOT_THE_STORE_ON_ANOTHER_MOUNT: i32 = 31;
const UNMOUNTED_AT_THE_CREATE: i32 = 32;
const NO_RECORD_ON_THE_MOUNT: i32 = 33;
const MOUNT_AT_THE_CREATE_ADMITTED: i32 = 34;

const MOUNT_DEADLINE: Duration = Duration::from_secs(60);
/// The mount case's forked copies share one cutoff, `MOUNT_DEADLINE - MOUNT_STOP` after the child's body starts.
const MOUNT_STOP: Duration = Duration::from_secs(10);

/// The forked process uses `root` as its filesystem root.
fn locked_under(root: &Path) -> Result<OwnerLock, i32> {
    use crate::bind::configfs_pin_tests::{NO_CHROOT, mount_code, own_user_namespace};
    use std::os::unix::ffi::OsStrExt;
    own_user_namespace(libc::CLONE_NEWNS)?;
    let binds = libc::MS_BIND | libc::MS_REC;
    mount_code(Path::new("/proc"), &root.join("proc"), c"", binds)?;
    let path = std::ffi::CString::new(root.as_os_str().as_bytes()).unwrap();
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    if unsafe { libc::chroot(path.as_ptr()) } != 0 || std::env::set_current_dir("/").is_err() {
        return Err(NO_CHROOT);
    }
    OwnerLock::acquire(Path::new("/state")).map_err(|_| NO_LOCK)
}

fn refused_on_another_mount(lock: &OwnerLock, admitted: i32) -> Result<(), i32> {
    let other = format!(
        "soak store: {} stands on another mount than the state directory",
        lock.state_dir().join(STORE_DIR).display()
    );
    match store_dir(lock) {
        Ok(_) => Err(admitted),
        Err(refusal) if refusal == other => Ok(()),
        Err(_) => Err(OTHER_REFUSAL),
    }
}

fn stores_on_other_mounts(root: &Path) -> Result<(), i32> {
    use crate::bind::configfs_pin_tests::mount_code;
    let lock = locked_under(root)?;
    store_dir(&lock).map_err(|_| SAME_MOUNT_REFUSED)?;
    let store = Path::new("/state").join(STORE_DIR);
    if !fs::symlink_metadata(&store).is_ok_and(|meta| meta.is_dir()) {
        return Err(NO_STORE_DIRECTORY);
    }
    mount_code(Path::new("none"), &store, c"tmpfs", 0)?;
    refused_on_another_mount(&lock, TMPFS_ADMITTED)?;
    mount_code(Path::new("/beside"), &store, c"", libc::MS_BIND)?;
    refused_on_another_mount(&lock, BIND_ADMITTED)
}

fn stores_behind_a_bind_of_the_state_directory_over_itself(root: &Path) -> Result<(), i32> {
    use crate::bind::configfs_pin_tests::mount_code;
    let lock = locked_under(root)?;
    let state = Path::new("/state");
    let store = state.join(STORE_DIR);
    match fs::symlink_metadata(&store) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Err(STORE_STANDS),
    }
    mount_code(state, state, c"", libc::MS_BIND)?;
    let named = HeldDir::open(state).unwrap();
    if lock.directory().shares_mount(&named.0).unwrap() {
        return Err(ONE_MOUNT);
    }
    let (held, _) = store_dir(&lock).map_err(|_| SECOND_MOUNT_REFUSED)?;
    if !lock.directory().shares_mount(&held.0).unwrap() {
        return Err(STORE_ON_THE_PATHS_MOUNT);
    }
    mount_code(&store, &store, c"", libc::MS_BIND)?;
    let seen = HeldDir::open(&store).unwrap();
    let [above, seen, held] = [&named, &seen, &held].map(|dir| Place::of(&dir.0).unwrap());
    if seen.mount == above.mount || (seen.dev, seen.ino) != (held.dev, held.ino) {
        return Err(NOT_THE_STORE_ON_ANOTHER_MOUNT);
    }
    refused_on_another_mount(&lock, SPLIT_VIEW_ADMITTED)
}

/// Between store creation and open, the hook mounts tmpfs at the store path and writes `shard-1`.
/// The opened directory fails the mount comparison even though it contains `shard-1`.
fn a_store_mounted_with_a_record_behind_its_create(root: &Path) -> Result<(), i32> {
    use crate::bind::configfs_pin_tests::mount_code;
    let lock = locked_under(root)?;
    let store = Path::new("/state").join(STORE_DIR);
    let mounted = std::rc::Rc::new(std::cell::Cell::new(None));
    let into = mounted.clone();
    let mount: Box<dyn FnOnce()> = Box::new(move || {
        let recorded = mount_code(Path::new("none"), &store, c"tmpfs", 0).and_then(|()| {
            fs::write(store.join("shard-1"), b"a shard record").map_err(|_| NO_RECORD_ON_THE_MOUNT)
        });
        into.set(Some(recorded));
    });
    BEHIND.set(Some((Admission::Made, mount)));
    let judged = refused_on_another_mount(&lock, MOUNT_AT_THE_CREATE_ADMITTED);
    drop(BEHIND.take());
    mounted.take().ok_or(UNMOUNTED_AT_THE_CREATE)??;
    judged
}

fn skipped(copy: &str, code: i32) -> bool {
    use crate::bind::configfs_pin_tests::{MOUNT_FAILED, NO_MOUNT};
    let failed = match code {
        0 => return false,
        NO_MOUNT => return true,
        MOUNT_FAILED => "premise: a mount fails with an error other than a refusal",
        NO_LOCK => "premise: the owner lock of `/state` is taken in the namespace",
        SAME_MOUNT_REFUSED => "a store directory on the state directory's mount is refused",
        NO_STORE_DIRECTORY => "premise: the first call leaves a directory at the store's path",
        TMPFS_ADMITTED => "a tmpfs mounted at the store directory is admitted",
        BIND_ADMITTED => {
            "a directory of the state directory's file system bound at the store directory is admitted"
        }
        OTHER_REFUSAL => "a store directory on another mount is refused for another reason",
        ONE_MOUNT => {
            "premise: behind a bind of the state directory over itself, its path leads to another mount \
             than the lock's descriptor stands on"
        }
        SECOND_MOUNT_REFUSED => {
            "the store is refused where the state path leads to a second mount of the locked directory"
        }
        STORE_ON_THE_PATHS_MOUNT => {
            "the returned store stands on another mount than the lock's descriptor"
        }
        SPLIT_VIEW_ADMITTED => {
            "a bind of the store directory over itself at its path in the state path's view alone is admitted"
        }
        STORE_STANDS => {
            "premise: a lookup ahead of the copy's first call finds no entry at the store's path"
        }
        NOT_THE_STORE_ON_ANOTHER_MOUNT => {
            "premise: behind a bind of the store directory over itself, the state path leads to the held store \
             directory on another mount than the state path's"
        }
        UNMOUNTED_AT_THE_CREATE => {
            "premise: the call creates the store directory and runs the mount behind the create"
        }
        NO_RECORD_ON_THE_MOUNT => "premise: the tmpfs mounted at the store's name takes a record",
        NO_RECORDS => "premise: the copy writes its store and its local records",
        RESET_REMOVED => "a reset over a file mounted at an entry's name reaches an unlink",
        RESET_UNREFUSED => {
            "a reset over a file mounted at an entry's name ends otherwise than naming the mount"
        }
        MOUNT_AT_THE_CREATE_ADMITTED => {
            "a tmpfs mounted at the store's name behind the store directory's create is admitted"
        }
        _ => panic!("{copy} exited {code}"),
    };
    panic!("{copy}: {failed}");
}

/// Each forked copy of the mount case gets a fresh root.
fn mount_root(name: &str) -> PathBuf {
    let root = state(name);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    for (name, mode) in [("state", 0o700), ("beside", 0o700), ("proc", 0o755)] {
        DirBuilder::new()
            .mode(mode)
            .create(root.join(name))
            .unwrap();
    }
    root
}

fn remove_mount_root(root: &Path) {
    fs::remove_dir(root.join("proc")).unwrap();
    fs::remove_dir(root.join("beside")).unwrap();
    remove(&root.join("state"));
    fs::remove_dir(root).unwrap();
}

/// A dedicated child isolates the fork from the test runner.
#[test]
fn a_store_directory_on_another_mount_than_the_state_directory_is_refused() {
    run_body(
        "soak::store::tests::a_store_directory_on_another_mount_than_the_state_directory_is_refused",
        MOUNT_DEADLINE,
        || {
            let until = Instant::now() + (MOUNT_DEADLINE - MOUNT_STOP);
            let code = |outcome: Result<(), i32>| outcome.err().unwrap_or(0);
            let mounts = mount_root("mounts");
            let other = in_a_copy_by(until, || code(stores_on_other_mounts(&mounts)));
            let made = fs::symlink_metadata(mounts.join("state").join(STORE_DIR))
                .map(|meta| meta.is_dir())
                .map_err(|error| error.kind());
            remove_mount_root(&mounts);
            let split = mount_root("split-view");
            let behind = in_a_copy_by(until, || {
                code(stores_behind_a_bind_of_the_state_directory_over_itself(
                    &split,
                ))
            });
            remove_mount_root(&split);
            let created = mount_root("mount-at-create");
            let listed = in_a_copy_by(until, || {
                code(a_store_mounted_with_a_record_behind_its_create(&created))
            });
            remove_mount_root(&created);
            let skips = [
                skipped("the copy with mounts at the store's path", other),
                skipped("the copy behind a bind of the state directory", behind),
                skipped(
                    "the copy with a mount at the store's path behind its create",
                    listed,
                ),
            ];
            if other == 0 {
                assert_eq!(
                    made,
                    Ok(true),
                    "the store directory the same-mount call made stands in the state directory"
                );
            }
            if skips.contains(&true) {
                crate::bind::fixture::not_run(
                    "this host refuses a mount in a user and mount namespace",
                );
            }
        },
    );
}

const RESET_REMOVED: i32 = 40;
const RESET_UNREFUSED: i32 = 41;
const NO_RECORDS: i32 = 42;

fn a_reset_over_a_file_mounted_at(root: &Path, stored: bool) -> Result<(), i32> {
    use crate::bind::configfs_pin_tests::mount_code;
    let mut lock = locked_under(root)?;
    volume_session(&mut lock, "vol-0a").map_err(|_| NO_RECORDS)?;
    let state = Path::new("/state");
    let store = state.join(STORE_DIR);
    let written = ["authority", "authority-refused-0a1b"]
        .iter()
        .try_for_each(|name| fs::write(state.join(name), name))
        .and_then(|()| fs::write("/beside/file", b"a mounted file"));
    written.map_err(|_| NO_RECORDS)?;
    let (held, name, lead) = match stored {
        true => (
            store.as_path(),
            "shard-1",
            "soak store: the entry \"shard-1\" cannot be held to the store directory's mount, and nothing is \
             removed",
        ),
        false => (
            state,
            "authority-refused-0a1b",
            "local records: the entry \"authority-refused-0a1b\" cannot be held to the state directory's \
             mount, and nothing is removed",
        ),
    };
    mount_code(
        Path::new("/beside/file"),
        &held.join(name),
        c"",
        libc::MS_BIND,
    )?;
    let said = format!(
        "{lead}: {}; {UNPLACED}",
        record_mount::other_mount(held, name)?
    );
    let before = (names(&store), names(state));
    let (ended, reached) = scripted_run(&[], |_| {}, || emptied(&mut lock, &[]));
    let unlinked = reached.iter().any(|(step, _)| *step == RecordStep::Unlink);
    if unlinked || (names(&store), names(state)) != before {
        return Err(RESET_REMOVED);
    }
    match ended {
        Err(refused) if refused == said => Ok(()),
        _ => Err(RESET_UNREFUSED),
    }
}

#[test]
fn a_reset_over_a_file_mounted_at_an_entry_s_name_removes_nothing() {
    run_body(
        "soak::store::tests::a_reset_over_a_file_mounted_at_an_entry_s_name_removes_nothing",
        MOUNT_DEADLINE,
        || {
            let until = Instant::now() + (MOUNT_DEADLINE - MOUNT_STOP);
            let code = |outcome: Result<(), i32>| outcome.err().unwrap_or(0);
            let rows = [
                (
                    "the copy with a file mounted at the shard record's name",
                    true,
                ),
                (
                    "the copy with a file mounted at a local record's name",
                    false,
                ),
            ];
            let skips = rows.map(|(copy, stored)| {
                let root = mount_root("reset-mounted");
                let ended = in_a_copy_by(until, || {
                    code(a_reset_over_a_file_mounted_at(&root, stored))
                });
                let mounted = root.join("beside/file");
                if fs::symlink_metadata(&mounted).is_ok() {
                    fs::remove_file(&mounted).unwrap();
                }
                remove_mount_root(&root);
                skipped(copy, ended)
            });
            if skips.contains(&true) {
                crate::bind::fixture::not_run(
                    "this host refuses a mount in a user and mount namespace",
                );
            }
        },
    );
}

#[test]
fn a_reset_removes_no_file_that_takes_an_entry_s_name_behind_its_preflight() {
    use std::cell::Cell;
    let rows = [
        (
            "the first entry of the store directory",
            1,
            "watermark",
            true,
        ),
        ("a local record", 3, "authority", false),
        ("the store's last entry", 5, "shard-1", true),
    ];
    for (case, at, entry, stored) in rows {
        let state = state("reset-exchanged");
        let mut lock = lock(&state);
        volume_session(&mut lock, "vol-0a").unwrap();
        for name in ["authority", "authority-refused-0a1b"] {
            fs::write(state.join(name), name).unwrap();
        }
        let store = state.join(STORE_DIR);
        let other = state.join("kept");
        fs::write(&other, b"another file").unwrap();
        let target = match stored {
            true => store.join(entry),
            false => state.join(entry),
        };
        let (unlinks, taken) = (Cell::new(0), target.clone());
        let observe = move |step| {
            if step == RecordStep::Unlink {
                unlinks.set(unlinks.get() + 1);
                if unlinks.get() == at {
                    fs::rename(&other, &taken).unwrap();
                }
            }
        };
        let (ended, _) = scripted_run(&[], observe, || emptied(&mut lock, &[]));
        let stands = fs::read(&target).ok();
        drop(lock);
        remove(&state);
        let refused = ended.expect_err(case);
        let named = format!("the entry {entry:?} is not removed");
        let cause = "its name links another file than the one pinned";
        assert!(
            refused.contains(&named) && refused.ends_with(cause),
            "{case}: {refused}"
        );
        assert_eq!(
            stands.as_deref(),
            Some(&b"another file"[..]),
            "{case}: the file that took the name stands with its bytes"
        );
    }
}

/// A shardless reset pins each store entry during its listing. The reset preserves the replacement file when
/// the name refers to a different file than the one pinned during listing.
#[test]
fn a_reset_over_a_store_with_no_shard_record_removes_no_file_exchanged_for_an_entry_its_look_judged()
 {
    use std::cell::Cell;
    use std::os::unix::ffi::OsStringExt;
    let rows: [(&str, std::ffi::OsString, &str); 2] = [
        (
            "an empty staged watermark",
            "watermark.tmp".into(),
            r#"the entry "watermark.tmp" is not removed"#,
        ),
        (
            "a name with a byte outside UTF-8",
            std::ffi::OsString::from_vec(b"note-\xff".to_vec()),
            r#"the entry "note-\xFF" is not removed"#,
        ),
    ];
    for (case, entry, named) in rows {
        for exchanged in [true, false] {
            let (state, mut lock) = shardless("reset-look-exchanged");
            let target = state.join(STORE_DIR).join(&entry);
            staged(&target, b"");
            let other = state.join("kept");
            fs::write(&other, b"a cut watermark").unwrap();
            let (unlinks, taken) = (Cell::new(0), target.clone());
            let observe = move |step| {
                if step == RecordStep::Unlink {
                    unlinks.set(unlinks.get() + 1);
                    if exchanged && unlinks.get() == 1 {
                        fs::rename(&other, &taken).unwrap();
                    }
                }
            };
            let (ended, _) = scripted_run(&[], observe, || emptied(&mut lock, &[]));
            let stands = fs::read(&target).ok();
            drop(lock);
            remove(&state);
            if !exchanged {
                assert_eq!(
                    (ended, stands),
                    (Ok(2), None),
                    "{case}: with no exchange the reset removes the watermark and the entry"
                );
                continue;
            }
            let refused = ended.expect_err(case);
            let cause = "its name links another file than the one pinned";
            assert!(
                refused.contains(named) && refused.ends_with(cause),
                "{case}: {refused}"
            );
            assert_eq!(
                stands.as_deref(),
                Some(&b"a cut watermark"[..]),
                "{case}: the file that took the name stands with its bytes"
            );
        }
    }
}

/// The look holds each file it opens to the device and inode that the listing recorded for its name.
#[test]
fn the_reset_s_look_refuses_a_plan_over_a_file_that_took_a_judged_name_behind_the_listing() {
    for entry in [
        "watermark",
        "watermark.tmp",
        "watermark.displaced",
        "page-1-0",
    ] {
        let (state, lock) = shardless("look-exchanged");
        let path = state.join(STORE_DIR);
        staged(&path.join("watermark.tmp"), b"");
        fs::copy(path.join("watermark"), path.join("watermark.displaced")).unwrap();
        plant_first_page(&path, &empty_first_page(), 0o600);
        let (dir, owner) = store_dir(&lock).unwrap();
        let store = LocalStore::over(dir.clone(), owner).unwrap();
        let looked = || {
            let names = dir.names().unwrap();
            let file = |name: &std::ffi::OsString| {
                let entry = fs::symlink_metadata(dir.at(name)).unwrap();
                (entry.dev(), entry.ino())
            };
            let listed: Vec<(u64, u64)> = names.iter().map(file).collect();
            let watermark = (names.iter().zip(&listed))
                .find(|(name, _)| **name == *"watermark")
                .map(|(_, at)| *at);
            (names, listed, watermark)
        };
        let (names, listed, watermark) = looked();
        let copy = state.join("copy");
        fs::copy(path.join(entry), &copy).unwrap();
        fs::rename(&copy, path.join(entry)).unwrap();
        let exchanged = unguarded(&store, watermark, (&names[..], &listed[..]), &[]);
        let (names, listed, watermark) = looked();
        let control = unguarded(&store, watermark, (&names[..], &listed[..]), &[]);
        drop(store);
        drop(lock);
        remove(&state);
        let refused = format!(
            "soak store: the entry {entry:?} is another file than the one the reset listed under that name, and \
             nothing is removed"
        );
        assert_eq!(exchanged, Err(refused), "{entry}");
        assert_eq!(
            control,
            Ok(()),
            "{entry}: the look admits the same bytes under a listing that holds the file"
        );
    }
}

/// If unlink returns ENOENT for a listed local record, the reset stops and leaves subsequent records in place.
#[test]
fn a_reset_ends_at_a_local_record_that_left_its_name_behind_the_listing() {
    use std::cell::Cell;
    let state = state("reset-left");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    for name in ["authority", "authority-refused-0a1b"] {
        fs::write(state.join(name), name).unwrap();
    }
    let (unlinks, from, to) = (Cell::new(0), state.join("authority"), state.join("aside"));
    let observe = move |step| {
        if step == RecordStep::Unlink {
            unlinks.set(unlinks.get() + 1);
            if unlinks.get() == 3 {
                fs::rename(&from, &to).unwrap();
            }
        }
    };
    let (ended, _) = scripted_run(&[], observe, || emptied(&mut lock, &[]));
    let stands = (
        fs::read(state.join("aside")).ok(),
        state.join("authority-refused-0a1b").exists(),
        state.join(STORE_DIR).join("shard-1").exists(),
    );
    drop(lock);
    remove(&state);
    let refused = ended.expect_err("a reset whose local record left its name");
    assert!(
        refused.contains("the entry \"authority\" is not removed or its removal is unconfirmed")
            && refused.ends_with("No such file or directory (os error 2)"),
        "{refused}"
    );
    assert_eq!(
        stands,
        (Some(b"authority".to_vec()), true, true),
        "(the record under the name it was moved to, the retained refusal, the store's last entry)"
    );
}

#[test]
fn a_mount_id_that_cannot_be_read_refuses_the_store_ahead_of_the_sync() {
    use crate::bind::record_step::{SCRIPT, Script};
    let state = state("no-mount-id");
    let lock = lock(&state);
    let read = store_dir(&lock).map(drop);
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let unread = behind_step(
        Admission::Store,
        || crate::bind::UNREPORTED.set(libc::STATX_MNT_ID),
        || store_dir(&lock).map(drop),
    );
    crate::bind::UNREPORTED.set(0);
    let reached = SCRIPT.take().expect("the script this case set").reached;
    assert_eq!(
        (read, unread, reached),
        (
            Ok(()),
            Err("soak store: unsupported".to_owned()),
            Vec::new()
        ),
        "(the store with each mount ID read, the store where the answers behind its open hold no mount ID, \
         the directory steps that call reached)"
    );
    drop(lock);
    remove(&state);
}

/// A store directory with a record appears at the store's name behind a hold that found no entry there:
/// `held_dir` refuses the name and the record keeps its bytes.
#[test]
fn a_store_that_takes_its_name_behind_a_hold_that_found_none_is_refused_and_keeps_its_record() {
    let state = state("hold-appears");
    let lock = lock(&state);
    let held = Hold::take(&lock);
    let store = state.join(STORE_DIR);
    DirBuilder::new().mode(0o700).create(&store).unwrap();
    fs::write(store.join("shard-1"), b"a shard record").unwrap();
    let refused = held_dir(&lock, held).map(drop);
    let kept = fs::read(store.join("shard-1")).unwrap();
    let expected = format!(
        "soak store: an entry took {} behind this run's first open of that name",
        lock.state_dir().join(STORE_DIR).display()
    );
    drop(lock);
    remove(&state);
    assert_eq!(refused, Err(expected));
    assert_eq!(kept, b"a shard record", "the record keeps its bytes");
}

/// Behind the create of the store directory and ahead of its open, a directory that holds a record takes the
/// store's name: `held_dir` refuses the directory it opened, which is no directory it made.
#[test]
fn a_directory_with_a_record_that_takes_the_created_store_s_name_ahead_of_its_open_is_refused() {
    let state = state("hold-made");
    let lock = lock(&state);
    let store = state.join(STORE_DIR);
    let named = store.clone();
    let refused = behind_step(
        Admission::Made,
        move || {
            drop(set_aside(&named, 0o700));
            fs::write(named.join("shard-1"), b"a shard record").unwrap();
        },
        || store_dir(&lock).map(drop),
    );
    let kept = fs::read(store.join("shard-1")).unwrap();
    let made = fs::read_dir(aside(&store)).unwrap().count();
    let expected = format!(
        "soak store: {} holds an entry at the open behind its create",
        lock.state_dir().join(STORE_DIR).display()
    );
    fs::remove_dir(aside(&store)).unwrap();
    drop(lock);
    remove(&state);
    assert_eq!(refused, Err(expected));
    assert_eq!(kept, b"a shard record", "the record keeps its bytes");
    assert_eq!(made, 0, "the directory the call made holds no entry");
}

/// `MADE` opens the directory the call created; every other row replaces it between the create and the open.
/// `held_dir` checks the opened directory's mount ID, link count, owner, and mode before listing it.
/// The listing precedes the state directory's sync, which the script records as `RecordStep::DirectorySync`.
/// Root can list the mode-`0o300` directory, so `REMOVED` passes as root whether `held_dir` checks the link
/// count before or after listing.
#[test]
fn a_created_store_directory_is_listed_behind_its_mount_link_count_owner_and_mode_checks_and_ahead_of_the_sync()
 {
    use crate::bind::record_step::{SCRIPT, Script};
    const MADE: &str = "the directory the call made";
    const SHARED: &str = "a directory open to its group that holds a record";
    const UNREAD: &str =
        "a private directory that holds a record, where no answer behind its open holds a mount ID";
    const REMOVED: &str = "a private directory the user cannot list, removed behind its open";
    const HOLDS: &str = "a private directory that holds a record";
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for row in [MADE, SHARED, UNREAD, REMOVED, HOLDS] {
        let state = state("hold-made-order");
        let lock = lock(&state);
        let store = state.join(STORE_DIR);
        let named = store.clone();
        let replace = move || {
            let mode = match row {
                SHARED => 0o750,
                REMOVED => 0o300,
                _ => 0o700,
            };
            drop(set_aside(&named, mode));
            match row {
                REMOVED => {
                    let remove: Box<dyn FnOnce()> =
                        Box::new(move || fs::remove_dir(&named).unwrap());
                    BEHIND.set(Some((Admission::Opened, remove)));
                }
                _ => fs::write(named.join("shard-1"), b"a shard record").unwrap(),
            }
            if row == UNREAD {
                crate::bind::UNREPORTED.set(libc::STATX_MNT_ID);
            }
        };
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        if row != MADE {
            BEHIND.set(Some((Admission::Made, Box::new(replace))));
        }
        let judged = store_dir(&lock).map(drop);
        let unrun = BEHIND.take().is_some();
        crate::bind::UNREPORTED.set(0);
        let reached = SCRIPT.take().expect("the script this case set").reached;
        let kept = fs::read(store.join("shard-1")).map_err(|error| error.kind());
        let path = lock.state_dir().join(STORE_DIR);
        drop(lock);
        if row != MADE {
            fs::remove_dir(aside(&store)).unwrap();
        }
        remove(&state);
        seen.push((row, unrun, judged, reached, kept));
        let path = path.display();
        let refusal = match row {
            MADE => None,
            SHARED => Some(format!(
                "soak store: {path} is not a private directory of this user; {PRIVATE_STORE}"
            )),
            UNREAD => Some("soak store: unsupported".to_owned()),
            REMOVED => Some(format!(
                "soak store: the directory this run holds at {path} was removed"
            )),
            _ => Some(format!(
                "soak store: {path} holds an entry at the open behind its create"
            )),
        };
        let steps = match row {
            MADE => vec![
                (RecordStep::DirectoryOpen, None),
                (RecordStep::DirectorySync, None),
            ],
            _ => Vec::new(),
        };
        let record = match row {
            MADE | REMOVED => Err(std::io::ErrorKind::NotFound),
            _ => Ok(b"a shard record".to_vec()),
        };
        expected.push((row, false, refusal.map_or(Ok(()), Err), steps, record));
    }
    assert_eq!(
        seen, expected,
        "(what stands at the store's name at the open behind its create; premise: a hook was left unrun; the \
         refusal; the directory steps the call reached, the state directory's open and sync for the directory \
         it made and none ahead of a refusal; the bytes of the record under the store's name)"
    );
}

#[test]
fn a_created_store_directory_removed_or_opened_to_its_group_behind_its_listing_is_refused_ahead_of_the_sync()
 {
    const REMOVED: &str = "removed";
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for row in [REMOVED, "opened to its group"] {
        let state = state("hold-made-listed");
        let lock = lock(&state);
        let named = state.join(STORE_DIR);
        let change = move || match row {
            REMOVED => fs::remove_dir(&named).unwrap(),
            _ => fs::set_permissions(&named, fs::Permissions::from_mode(0o750)).unwrap(),
        };
        let judged = scripted_run(
            &[],
            |_| {},
            || behind_step(Admission::Listed, change, || store_dir(&lock).map(drop)),
        );
        let path = lock.state_dir().join(STORE_DIR);
        drop(lock);
        remove(&state);
        seen.push((row, judged));
        let path = path.display();
        let refusal = match row {
            REMOVED => format!("soak store: the directory this run holds at {path} was removed"),
            _ => format!(
                "soak store: {path} is not a private directory of this user; {PRIVATE_STORE}"
            ),
        };
        expected.push((row, (Err(refusal), Vec::new())));
    }
    assert_eq!(
        seen, expected,
        "(what happens to the directory the call made behind its listing; (the refusal; the directory steps \
         the call reached, none ahead of a refusal))"
    );
}

#[test]
fn a_store_directory_removed_behind_its_open_is_refused_by_its_link_count() {
    const MADE: &str = "`held_dir` made the directory";
    const TAKEN: &str =
        "the hold opened the directory, and a private directory took its name behind the removal";
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for row in ["the hold opened the directory", MADE, TAKEN] {
        let state = state("hold-removed");
        let lock = lock(&state);
        let store = state.join(STORE_DIR);
        let refused = if row == MADE {
            let named = store.clone();
            behind_step(
                Admission::Opened,
                move || fs::remove_dir(&named).unwrap(),
                || store_dir(&lock).map(drop),
            )
        } else {
            DirBuilder::new().mode(0o700).create(&store).unwrap();
            let held = Hold::take(&lock);
            fs::remove_dir(&store).unwrap();
            if row == TAKEN {
                DirBuilder::new().mode(0o700).create(&store).unwrap();
            }
            held_dir(&lock, held).map(drop)
        };
        let named = fs::symlink_metadata(&store)
            .map(|named| named.is_dir())
            .map_err(|error| error.kind());
        let removed = format!(
            "soak store: the directory this run holds at {} was removed",
            lock.state_dir().join(STORE_DIR).display()
        );
        drop(lock);
        remove(&state);
        seen.push((row, refused, named));
        let stands = if row == TAKEN {
            Ok(true)
        } else {
            Err(std::io::ErrorKind::NotFound)
        };
        expected.push((row, Err(removed), stands));
    }
    assert_eq!(
        seen, expected,
        "(how the run came to hold the directory it then lost; the refusal; whether a directory stands at the \
         store's name)"
    );
}

/// `held_dir` returns the directory the hold opened where another directory stands under the store's name, and
/// the client's records go to the held directory.
#[test]
fn the_store_client_writes_the_held_directory_where_a_stand_in_took_its_name_behind_the_hold() {
    let state = state("hold-stand-in");
    let mut lock = lock(&state);
    let first = volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get());
    let store = state.join(STORE_DIR);
    let held = Hold::take(&lock);
    let aside = set_aside(&store, 0o700);
    let volume = VolumeId::new("vol-0a").unwrap();
    let second = held_dir(&lock, held)
        .and_then(|(dir, owner)| open_in(dir, owner, &volume, Reach::Shared))
        .map(|opened| opened.session.epoch().get());
    let stand_in = fs::read_dir(&store).unwrap().count();
    fs::remove_dir(&store).unwrap();
    fs::rename(&aside, &store).unwrap();
    let attempts = shard_record(&state).attempts;
    drop(lock);
    remove(&state);
    assert_eq!(
        (first, second),
        (Ok(2), Ok(4)),
        "the second run's session follows the held store's record"
    );
    assert_eq!(stand_in, 0, "the stand-in receives no record");
    assert_eq!(attempts, 2, "the held store's record holds both bumps");
}

#[test]
fn two_shared_clients_of_a_directory_raise_different_keys_into_one_watermark_log() {
    let state = state("shared-log");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let record = shard_record(&state);
    let (mut one, _) = gated_client(&lock).unwrap();
    let (mut two, _) = gated_client(&lock).unwrap();
    let shards = [2, 3].map(|shard| Shard::new(shard).unwrap());
    let created = [(&mut one, shards[0]), (&mut two, shards[1])].map(|(client, shard)| {
        let record = ShardRecord { shard, ..record };
        client.create_shard(record).map(|read| read.version())
    });
    drop((one, two));
    let log = FileLog::new(state.join(STORE_DIR).join("watermark")).unwrap();
    let mark = log.load().unwrap();
    let marked = shards.map(|shard| mark.shard_mark(shard).map(|(version, _)| version));
    drop(lock);
    remove(&state);
    assert_eq!(
        (created, marked),
        ([Ok(Version::FIRST); 2], [Some(Version::FIRST); 2]),
        "(each client's create of its own shard; the watermark file's mark of each shard)"
    );
}

fn created_for(clients: &RangesStore<'_>, owner: u8, record: &ShardRecord) {
    let (mut client, (shard, ..)) = clients.client(owner).unwrap();
    assert_eq!(shard.get(), 1 + u32::from(owner), "a shard of its own");
    let record = ShardRecord { shard, ..*record };
    client.create_shard(record).expect("the owner's shard");
}

#[test]
fn a_lost_log_beside_any_one_owner_s_shard_record_is_refused_and_seeded_by_no_owner_s_open() {
    let record = {
        let state = state("ranges-record");
        let mut lock = lock(&state);
        volume_session(&mut lock, "vol-0a").unwrap();
        let record = shard_record(&state);
        drop(lock);
        remove(&state);
        record
    };
    for standing in [0, 1] {
        let state = state(&format!("ranges-lost-{standing}"));
        let lock = lock(&state);
        let store = RangesStore::open(&lock, 2).expect("an empty root seeds its log");
        created_for(&store, standing, &record);
        drop(store);
        let watermark = state.join("soak-store/watermark");
        let marked = fs::read(&watermark).unwrap();
        fs::remove_file(&watermark).unwrap();
        let lost = RangesStore::open(&lock, 2).map(drop);
        let lost = lost.map_err(|refused| refused.contains(RESTORE));
        let client = (0..2).map(|owner| {
            let store = RangesStore::open(&lock, 2).ok()?;
            store.client(owner).map(drop).ok()
        });
        let opened = client.flatten().count();
        let seeded = watermark.exists();
        fs::write(&watermark, &marked).unwrap();
        fs::set_permissions(&watermark, fs::Permissions::from_mode(0o600)).unwrap();
        let restored = RangesStore::open(&lock, 2).map(drop);
        drop(lock);
        remove(&state);
        assert_eq!(
            (lost, opened, seeded, restored),
            (Err(true), 0, false, Ok(())),
            "with the record of owner {standing} alone: (the open over a lost log names the restore; the \
             clients it gives; a log stands behind it; the open over the log put back)"
        );
    }
}

#[test]
fn an_absent_shard_whose_mark_the_shared_log_holds_is_refused_beside_a_standing_one() {
    let state = state("ranges-absent");
    let mut held = lock(&state);
    volume_session(&mut held, "vol-0a").unwrap();
    let record = shard_record(&state);
    let store = RangesStore::open(&held, 2).expect("one shard stands and the other was never made");
    created_for(&store, 1, &record);
    drop(store);
    fs::remove_file(state.join("soak-store/shard-2")).unwrap();
    let refused = RangesStore::open(&held, 2).map(drop);
    let other = RangesStore::open(&held, 1).map(drop);
    drop(held);
    remove(&state);
    let line =
        format!("soak store: shard 2 is absent while the watermark holds its mark; {RESTORE}");
    assert_eq!(refused, Err(line));
    assert_eq!(other, Ok(()), "control: the standing shard alone opens");
}

const RANGES: [&str; 2] = ["vol-0123456789abcd20", "vol-0123456789abcd21"];
fn local_drive() -> Mappings {
    let sample = crate::bind::mappings_tests::sample(None);
    let nvme = NvmeBinding {
        kind: crate::bind::DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        ..sample.nvme.clone().unwrap()
    };
    Mappings {
        nvme: Some(nvme),
        ..sample
    }
}

fn first_records(lock: &OwnerLock) -> Result<(), String> {
    let layout = crate::failover::sim::layout();
    let store = RangesStore::open(lock, 2)?;
    store.first_records(&RANGES.map(|range| (range, layout)), &local_drive())
}

fn stored(state: &Path) -> Vec<(String, Vec<u8>)> {
    let store = state.join(STORE_DIR);
    let read = |name: String| {
        let bytes = fs::read(store.join(&name)).unwrap();
        (name, bytes)
    };
    names(&store).into_iter().map(read).collect()
}

fn records(state: &Path) -> Vec<(String, Vec<u8>)> {
    let mut stored = stored(state);
    stored.retain(|(name, _)| name != "watermark");
    stored
}

#[test]
fn the_first_start_of_a_split_drive_makes_each_range_s_records_and_a_later_one_writes_none() {
    let state = state("ranges-first");
    let held = lock(&state);
    let made = first_records(&held);
    let first = stored(&state);
    let again = first_records(&held);
    let second = stored(&state);
    drop(held);
    remove(&state);
    assert_eq!((made, again), (Ok(()), Ok(())));
    let names: Vec<&str> = first.iter().map(|(name, _)| name.as_str()).collect();
    let volumes = RANGES.map(|range| format!("volume-{range}"));
    assert_eq!(
        names,
        [
            "page-1-0",
            "page-2-0",
            "shard-1",
            "shard-2",
            &volumes[0],
            &volumes[1],
            "watermark"
        ]
    );
    assert_eq!(second, first, "the later start writes no record");
}

#[test]
fn a_start_that_ended_at_any_step_of_the_first_records_is_finished_by_the_next() {
    let whole = {
        let state = state("ranges-whole");
        let held = lock(&state);
        let (made, reached) = scripted_run(&[], |_| {}, || first_records(&held));
        let whole = (made, records(&state), reached.len());
        drop(held);
        remove(&state);
        whole
    };
    let (made, records_made, steps) = whole;
    assert_eq!((made, records_made.len()), (Ok(()), 6));
    let (mut between, mut inside) = (0, 0);
    for cut in 0..steps {
        let state = state(&format!("ranges-cut-{cut}"));
        let held = lock(&state);
        let step = std::cell::Cell::new(0);
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let observe = move |_| {
                assert_ne!(step.replace(step.get() + 1), cut, "the start ends here");
            };
            scripted_run(&[], observe, || first_records(&held))
        }));
        SCRIPT.with(|script| script.borrow_mut().take());
        let left = records(&state);
        let stands = |name: &str| left.iter().any(|(left, _)| left == name);
        between += usize::from(stands("shard-1") && left.len() == 3);
        inside += usize::from(!stands("shard-1") && !left.is_empty());
        let finished = first_records(&held);
        let behind = records(&state);
        drop(held);
        remove(&state);
        assert!(ended.is_err(), "step {cut} is reached");
        assert_eq!((finished, &behind), (Ok(()), &records_made), "step {cut}");
    }
    assert!(
        between > 0 && inside > 0,
        "premise: a start ended between two ranges ({between}) and inside one ({inside})"
    );
}

#[test]
fn a_record_of_another_split_refuses_its_range_by_name_and_the_start_writes_nothing() {
    let layout = crate::failover::sim::layout();
    let whole = state("ranges-other");
    let held = lock(&whole);
    let store = RangesStore::open(&held, 2).unwrap();
    let old = ["vol-0123456789abcd30", "vol-0123456789abcd31"];
    let made = store.first_records(&old.map(|range| (range, layout)), &local_drive());
    drop(store);
    let first = stored(&whole);
    let refused = first_records(&held);
    let behind = stored(&whole);
    drop(held);
    remove(&whole);
    assert_eq!(made, Ok(()));
    let line = format!(
        "soak store: shard 1 names vol-0123456789abcd30, not vol-0123456789abcd20; {RESTORE}"
    );
    assert_eq!(refused, Err(line));
    assert_eq!(behind, first);
}

#[test]
fn a_later_range_s_record_of_another_volume_host_or_reach_keeps_the_first_range_from_its_records() {
    let own = {
        let state = state("ranges-own");
        let held = lock(&state);
        first_records(&held).unwrap();
        let store = RangesStore::open(&held, 2).unwrap();
        let (mut client, (shard, ..)) = store.client(1).unwrap();
        let own = *client
            .read::<ShardRecord>(Key::Shard(shard))
            .unwrap()
            .value();
        drop((client, store));
        drop(held);
        remove(&state);
        own
    };
    let volume = ShardRecord {
        active: VolumeId::new("vol-0a").unwrap(),
        ..own
    };
    let host = ShardRecord {
        owner: Host::new(2).unwrap(),
        ..own
    };
    let reach = ShardRecord {
        reach: Reach::Attached,
        ..own
    };
    for (row, record, names) in [
        ("volume", volume, "names vol-0a, not vol-0123456789abcd21; "),
        ("host", host, "names host 2 as owner, not host 1; "),
        (
            "reach",
            reach,
            "states Attached reach over a device of Instance reach, ",
        ),
    ] {
        let state = state(&format!("ranges-later-{row}"));
        let held = lock(&state);
        let store = RangesStore::open(&held, 2).unwrap();
        created_for(&store, 1, &record);
        drop(store);
        let first = stored(&state);
        let refused = first_records(&held).expect_err(row);
        let behind = stored(&state);
        drop(held);
        remove(&state);
        let line = format!("soak store: shard 2 {names}");
        assert!(refused.starts_with(&line), "{row}: {refused}");
        assert_eq!(behind, first, "{row}: no record of the first range stands");
    }
}

#[test]
fn a_range_whose_shard_record_was_lost_beside_its_mark_gets_none_from_a_later_start() {
    let state = state("ranges-lost-record");
    let held = lock(&state);
    first_records(&held).unwrap();
    fs::remove_file(state.join("soak-store/shard-2")).unwrap();
    let first = stored(&state);
    let refused = first_records(&held);
    let behind = stored(&state);
    let store = RangesStore::open(&held, 1).unwrap();
    fs::remove_file(state.join("soak-store/shard-1")).unwrap();
    let layout = crate::failover::sim::layout();
    let open = store.first_records(&[(RANGES[0], layout)], &local_drive());
    let left = names(&state.join(STORE_DIR));
    drop(store);
    drop(held);
    remove(&state);
    let line =
        format!("soak store: shard 2 is absent while the watermark holds its mark; {RESTORE}");
    assert_eq!(refused, Err(line));
    assert_eq!(behind, first, "the refused start writes nothing");
    let open = open.expect_err("a record lost behind the open");
    assert!(open.contains("Regression"), "{open}");
    assert!(
        !left.iter().any(|name| name.starts_with("shard-")),
        "{left:?}"
    );
}

#[test]
fn each_client_of_a_paced_store_gives_a_request_no_less_than_the_stated_time() {
    let state = state("ranges-paced");
    let held = lock(&state);
    first_records(&held).unwrap();
    let read = |call_us: u64| {
        let store = RangesStore::open(&held, 2).unwrap().paced(call_us);
        [0, 1].map(|owner| {
            let (mut client, (shard, ..)) = store.client(owner).unwrap();
            let began = Instant::now();
            client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
            began.elapsed()
        })
    };
    let least = Duration::from_millis(150);
    let paced = read(150_000);
    let bare = (0..20).any(|_| read(0).iter().all(|took| *took < least));
    drop(held);
    remove(&state);
    assert!(paced.iter().all(|took| *took >= least), "{paced:?}");
    assert!(
        bare,
        "control: a store with no pace takes less in one of 20 reads"
    );
}

#[test]
fn the_first_record_of_one_owner_s_volume_states_the_reach_of_its_device_and_opens_that_owner_s_client()
 {
    for (row, drive, reach) in [
        (
            "ebs",
            crate::bind::mappings_tests::sample(None),
            Reach::Shared,
        ),
        ("nvme", local_drive(), Reach::Instance),
    ] {
        let state = state(&format!("one-first-{row}"));
        let mut held = lock(&state);
        drive.write(&crate::bind::mappings_path(&state)).unwrap();
        let nvme = drive.nvme.clone().unwrap();
        let layout = crate::failover::sim::layout();
        let made = |held: &OwnerLock| {
            let store = RangesStore::open(held, 1)?;
            store.first_records(&[(&nvme.volume, layout)], &drive)
        };
        assert_eq!(made(&held), Ok(()), "{row}");
        let first = stored(&state);
        assert_eq!(made(&held), Ok(()), "{row}");
        assert_eq!(stored(&state), first, "{row}: a later start writes none");
        let record = shard_record(&state);
        assert_eq!(
            (record.active.as_str(), record.reach, record.attempts),
            (&*nvme.volume, reach, 0),
            "{row}"
        );
        let _assumed = crate::storage::device::assume_supplies(nvme.kind);
        let (_, mut client, (shard, ..)) = owner_client(&mut held, &nvme, 0).unwrap();
        let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
        assert_eq!(
            *read.value(),
            record,
            "{row}: the owner's own client reads it"
        );
        drop(client);
        drop(held);
        remove(&state);
    }
}

#[test]
fn a_reset_over_the_store_of_two_owners_empties_each_owner_s_local_records_ahead_of_the_last_entry()
{
    let state = state("reset-ranges");
    let mut held = lock(&state);
    volume_session(&mut held, "vol-0a").unwrap();
    let record = shard_record(&state);
    let store = RangesStore::open(&held, 2).expect("the root's store");
    created_for(&store, 1, &record);
    drop(store);
    let local = ["authority", "authority-refused-0a1b"];
    let kept = ["assignment", "host.key"];
    let dirs = [0, 1].map(|owner| state.join(format!("owner.{owner}")));
    for dir in &dirs {
        fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
        for name in kept.iter().chain(&local) {
            fs::write(dir.join(name), name).unwrap();
        }
    }
    let locks = [0, 1].map(|owner| lock(&dirs[owner]));
    let owners = [&*locks[0], &*locks[1]];
    let stored = state.join(STORE_DIR);
    let (pass, fail) = (Scripted::Pass, Scripted::Errno(libc::EIO));
    let unlink = RecordStep::Unlink;
    let whole = names(&stored).len();
    let mut outcomes = vec![(unlink, pass); whole - 1 + local.len()];
    outcomes.push((unlink, fail));
    let (cut, _) = scripted_run(&outcomes, |_| {}, || emptied_with(&mut held, &owners, &[]));
    let cut = cut.unwrap_err();
    assert!(
        cut.starts_with("owner 1: local records: the entry \"authority\" is not removed"),
        "{cut}"
    );
    assert_eq!(names(&stored), ["shard-1"], "the last entry stands");
    let refused = RangesStore::open(&held, 2).map(drop);
    let refused = refused.expect_err("a store with one shard record and no log");
    assert!(refused.contains(RESTORE), "{refused}");
    let completed = emptied_with(&mut held, &owners, &[]);
    let left = [0, 1].map(|owner| names(&dirs[owner]));
    let stands = names(&stored);
    let opened = RangesStore::open(&held, 2).map(drop);
    drop(locks);
    drop(held);
    for dir in &dirs {
        fs::remove_dir_all(dir).unwrap();
    }
    remove(&state);
    assert_eq!(completed, Ok(1 + local.len()), "the reset completes");
    assert_eq!(stands, [""; 0]);
    let identity = ["assignment", "bind.lock", "host.key"].map(str::to_owned);
    assert_eq!(left, [identity.to_vec(), identity.to_vec()]);
    assert_eq!(opened, Ok(()), "a first run behind the reset");
}

#[test]
fn a_failed_write_of_the_shared_log_refuses_every_live_client_and_every_join() {
    let state = state("shared-log-failed");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let record = shard_record(&state);
    let store = state.join(STORE_DIR);
    let key = |shard| Key::Shard(Shard::new(shard).unwrap());
    let (mut one, _) = gated_client(&lock).unwrap();
    let (mut two, _) = gated_client(&lock).unwrap();
    let (dir, own) = store_dir(&lock).unwrap();
    let (mut raw, _) = Shared::over(dir, own).map_err(Unopened::text).unwrap();
    for shard in [2, 3] {
        let shard = Shard::new(shard).unwrap();
        let value = ShardRecord { shard, ..record }.encode();
        assert_eq!(
            raw.write(&Key::Shard(shard), &Write::Create(value)),
            Outcome::Committed(Version::FIRST),
            "premise: two records with no mark, which one raise records whole"
        );
    }
    let fault = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let (failed, _) = scripted_run(
        &fault,
        |_| {},
        || {
            one.read_all::<ShardRecord>(&[key(2), key(3)])
                .into_iter()
                .map(|read| read.map(|read| read.version()))
                .collect::<Vec<_>>()
        },
    );
    let before = entries(&store);
    let read = two.read::<ShardRecord>(key(1)).map(|read| read.version());
    let four = ShardRecord {
        shard: Shard::new(4).unwrap(),
        ..record
    };
    let created = two.create_shard(four).map(|read| read.version());
    let joined = gated_client(&lock).map(drop);
    let loaded = raw.load().map(drop).map_err(|error| error.to_string());
    let (shard, bytes) = (store.join("shard-1"), before["shard-1"].2.clone());
    fs::write(&shard, b"cut").unwrap();
    let looks = std::rc::Rc::new(std::cell::Cell::new(0));
    let heard = std::rc::Rc::clone(&looks);
    SLOT_STEPS.set(Some(Box::new(move |_, _| {
        heard.set(heard.get() + 1);
        Ok(())
    })));
    let over_a_cut_shard = gated_client(&lock).map(drop);
    drop(SLOT_STEPS.take());
    fs::write(&shard, bytes).unwrap();
    let kept = entries(&store) == before;
    drop((one, two, raw));
    let next = gated_client(&lock).map(drop);
    drop(lock);
    remove(&state);
    let standing = "an earlier write of the store's shared watermark log failed";
    assert_eq!(
        (
            failed,
            read,
            created,
            (joined, loaded, over_a_cut_shard, looks.get()),
            kept,
            next
        ),
        (
            vec![Err(StoreError::Log); 2],
            Err(StoreError::Unavailable),
            Err(StoreError::Refused(Refusal::Unsent)),
            (
                Err(format!("soak watermark: {standing}")),
                Err(standing.to_owned()),
                Err(format!("soak watermark: {standing}")),
                0
            ),
            true,
            Ok(()),
        ),
        "(the reads whose raise failed; behind it another live client's read of a marked record and its \
         create, (a join, a load of the log through the shared handle, and a join over a shard record that does \
         not load, with the slot steps that join reached); whether every file of the store keeps its bytes; an open behind the last \
         client's end)"
    );
}

#[test]
fn a_join_over_a_log_below_a_live_client_s_marks_is_refused_with_every_file_as_it_stood() {
    let mut seen = Vec::new();
    for lost in [false, true] {
        let state = state(&format!("shared-join-below-{lost}"));
        let mut lock = lock(&state);
        volume_session(&mut lock, "vol-0a").unwrap();
        let store = state.join(STORE_DIR);
        let (log, record) = (store.join("watermark"), store.join("shard-1"));
        let (older, newer) = (fs::read(&log).unwrap(), store.join("older"));
        let key = Key::Shard(Shard::new(SHARD).unwrap());
        let (mut live, _) = gated_client(&lock).unwrap();
        let read = live.read::<ShardRecord>(key).unwrap();
        live.bump(&read).map(drop).unwrap();
        if lost {
            fs::remove_file(&log).unwrap();
            fs::remove_file(&record).unwrap();
        } else {
            staged(&newer, &older);
            fs::rename(&newer, &log).unwrap();
        }
        let before = entries(&store);
        let joined = gated_client(&lock).map(drop);
        let kept = entries(&store) == before;
        drop(live);
        drop(lock);
        remove(&state);
        seen.push((lost, joined, kept));
    }
    let below = "soak watermark: the log holds a mark that lies below one of a live client of this store or \
                 conflicts with it";
    assert_eq!(
        seen,
        [
            (false, Err(below.to_owned()), true),
            (true, Err(below.to_owned()), true),
        ],
        "(whether the log and the shard record were removed, or an older log took the log's name, behind a \
         live client's raise; the join; whether every file keeps its bytes and none is made)"
    );
}

#[test]
fn a_join_refused_ahead_of_its_write_leaves_the_live_client_and_the_next_join_running() {
    use crate::storage::store::OWNER_ERRNO;
    let mut seen = Vec::new();
    for case in ["failed lookup", "second link", "older log"] {
        let state = state(&format!("shared-join-refused-{}", case.replace(' ', "-")));
        let mut lock = lock(&state);
        volume_session(&mut lock, "vol-0a").unwrap();
        let store = state.join(STORE_DIR);
        let (log, aside) = (store.join("watermark"), state.join("aside"));
        let older = fs::read(&log).unwrap();
        let key = Key::Shard(Shard::new(SHARD).unwrap());
        let (mut live, _) = gated_client(&lock).unwrap();
        let read = live.read::<ShardRecord>(key).unwrap();
        let bumped = read.version().next().unwrap();
        live.bump(&read).map(drop).unwrap();
        match case {
            "failed lookup" => OWNER_ERRNO.set(Some(libc::EMFILE)),
            "second link" => fs::hard_link(&log, &aside).unwrap(),
            _ => {
                fs::rename(&log, &aside).unwrap();
                staged(&log, &older);
            }
        }
        let refused = gated_client(&lock).map(drop).is_err();
        assert_eq!(OWNER_ERRNO.take(), None, "{case}: the join took the errno");
        match case {
            "failed lookup" => {}
            "second link" => fs::remove_file(&aside).unwrap(),
            _ => fs::rename(&aside, &log).unwrap(),
        }
        let read = live.read::<ShardRecord>(key).map(|read| {
            let above = read.version() > bumped;
            (above, live.bump(&read).is_ok())
        });
        let joined = gated_client(&lock).map(drop);
        drop(live);
        drop(lock);
        remove(&state);
        seen.push((case, refused, read, joined));
    }
    let running = |case| (case, true, Ok((false, true)), Ok(()));
    assert_eq!(
        seen,
        ["failed lookup", "second link", "older log"].map(running),
        "a join whose lookup of the log's user fails, over a log with a second link, and over an older log: \
         (whether it is refused; behind it the live client's read, as whether it lies above the client's own \
         bump, and whether the client's next bump commits; the next join)"
    );
}

#[test]
fn a_join_writes_no_older_log_that_takes_the_name_behind_its_read() {
    const OLDER: &[u8] = include_bytes!("../storage/store/fixtures/watermark-v3.marks");
    let state = state("shared-join-replaced");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let log = state.join(STORE_DIR).join("watermark");
    let older = state.join("older");
    staged(&older, OLDER);
    let stood = fs::metadata(&older).unwrap().ino();
    let (live, _) = gated_client(&lock).unwrap();
    let to = log.clone();
    crate::storage::store::SIZED.set(Some(Box::new(move || fs::rename(&older, &to).unwrap())));
    let joined = gated_client(&lock).map(drop).is_err();
    let untaken = crate::storage::store::SIZED.take().is_some();
    let kept = (
        fs::metadata(&log).unwrap().ino() == stood,
        fs::read(&log).unwrap() == OLDER,
    );
    drop(live);
    drop(lock);
    remove(&state);
    assert!(
        !untaken,
        "premise: the older log took the name behind the join's first look"
    );
    assert_eq!(
        (joined, kept),
        (true, (true, true)),
        "(whether the join is refused; whether the format 3 log at the name keeps its inode and its bytes)"
    );
}

#[test]
fn a_join_over_a_log_that_conflicts_with_a_live_client_s_mark_is_refused_with_the_log_as_it_stood()
{
    let (state, other) = (
        state("shared-join-conflict"),
        state("shared-join-conflicting"),
    );
    let (mut lock, mut second) = (lock(&state), Held::acquire(&other).unwrap());
    volume_session(&mut lock, "vol-0a").unwrap();
    for _ in 0..2 {
        volume_session(&mut second, "vol-0a").unwrap();
    }
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let (mut live, _) = gated_client(&lock).unwrap();
    let read = live.read::<ShardRecord>(key).unwrap();
    live.replace(&read, *read.value()).unwrap();
    let [log, conflicting] = [&state, &other].map(|state| state.join(STORE_DIR).join("watermark"));
    let marks = [&log, &conflicting].map(|log| {
        let mark = FileLog::new(log.clone()).unwrap().load().unwrap();
        let (version, value) = mark.shard_mark(Shard::new(SHARD).unwrap()).unwrap();
        (version.get(), value)
    });
    fs::rename(&conflicting, &log).unwrap();
    let before = entries(&state.join(STORE_DIR));
    let joined = gated_client(&lock).map(drop);
    let kept = entries(&state.join(STORE_DIR)) == before;
    drop((live, lock, second));
    remove(&state);
    remove(&other);
    assert_eq!(
        marks,
        [(3, (1, 1)), (3, (1, 2))],
        "premise: the live client's mark, and the log's mark of the same version with a later value"
    );
    let text = "soak watermark: the log holds a mark that lies below one of a live client of this store or \
                conflicts with it";
    assert_eq!((joined, kept), (Err(text.to_owned()), true));
}

#[test]
fn a_shared_log_behind_a_failed_one_syncs_a_new_entry_ahead_of_its_first_mark() {
    let mut seen = Vec::new();
    for stopped in [false, true] {
        let state = state(&format!("shared-log-renewed-{stopped}"));
        let mut lock = lock(&state);
        volume_session(&mut lock, "vol-0a").unwrap();
        let record = shard_record(&state);
        let (mut client, _) = gated_client(&lock).unwrap();
        for shard in [3, 2] {
            let shard = Shard::new(shard).unwrap();
            client
                .create_shard(ShardRecord { shard, ..record })
                .map(drop)
                .unwrap();
        }
        drop(client);
        let log = state.join(STORE_DIR).join("watermark");
        let bytes = fs::read(&log).unwrap();
        assert_ne!(
            Watermark::decode(&bytes).unwrap().encode().unwrap(),
            bytes,
            "premise: the log's slots stand in the order of its raises, against key order"
        );
        if stopped {
            let stop = |step| {
                if step == RecordStep::Unlink {
                    std::panic::panic_any("the open stops ahead of its unlink");
                }
            };
            let run = || scripted_run(&[], stop, || gated_client(&lock).map(drop));
            let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
            assert!(ended.is_err(), "premise: the open stopped");
            drop(crate::bind::record_step::SCRIPT.take());
        }
        let first = File::open(&log).unwrap();
        let (opened, steps) = entry_steps(&log, || false, || gated_client(&lock));
        let stood = first.metadata().unwrap().ino();
        let synced = synced_again(stood, &steps);
        let kept = fs::read(&log).unwrap() == bytes;
        let joined = gated_client(&lock).map(drop);
        let opened = opened.map(drop);
        let left = names(&state.join(STORE_DIR));
        drop(lock);
        remove(&state);
        seen.push((opened, synced, kept, joined, left));
    }
    let left = [
        "page-1-0",
        "page-2-0",
        "page-3-0",
        "shard-1",
        "shard-2",
        "shard-3",
        "watermark",
    ];
    let row = || (Ok(()), true, true, Ok(()), left.map(str::to_owned).to_vec());
    assert_eq!(
        seen,
        [row(), row()],
        "a first shared open of a directory, and one behind an open that stopped ahead of its unlink: (the open; \
         whether it syncs a new entry of the log; whether the log keeps its bytes; a join; the store's entries)"
    );
}

#[test]
fn a_shared_client_s_raise_keeps_the_checkpoint_that_another_client_adopted() {
    use crate::failover::records::NamedCheckpoint;
    let state = state("shared-log-adopted");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let marks = || {
        let log = FileLog::new(state.join(STORE_DIR).join("watermark")).unwrap();
        log.load().unwrap()
    };
    let (mut one, _) = gated_client(&lock).unwrap();
    let (mut two, _) = gated_client(&lock).unwrap();
    let read = one.read::<ShardRecord>(key).unwrap();
    let named = NamedCheckpoint {
        slot: 0,
        session: crate::net::ownership::session_of(1, 2 * read.value().attempts),
        capture: 1,
        units: 1,
    };
    let published = ShardRecord {
        checkpoint: Some(named),
        ..*read.value()
    };
    let bare = marks();
    one.replace(&read, published).unwrap();
    let adopted = marks();
    let raised = two.read::<ShardRecord>(key).map(|read| read.version());
    let after = marks();
    drop((one, two));
    drop(lock);
    remove(&state);
    assert_ne!(bare, adopted, "premise: the publish raised the log");
    assert_eq!(
        (raised, after),
        (Ok(read.version().next().unwrap()), adopted),
        "(another client's read of the published record, which raises its own mark; the log behind it, \
         which still holds the checkpoint the publishing client adopted)"
    );
}

#[test]
fn a_shared_client_s_raise_records_the_presence_it_observed_and_the_next_open_admits_the_record() {
    use crate::failover::records::NamedCheckpoint;
    let state = state("shared-log-presence");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let (mut one, _) = gated_client(&lock).unwrap();
    let read = one.read::<ShardRecord>(key).unwrap();
    let named = NamedCheckpoint {
        slot: 0,
        session: crate::net::ownership::session_of(1, 2 * read.value().attempts),
        capture: 1,
        units: 1,
    };
    let published = ShardRecord {
        checkpoint: Some(named),
        ..*read.value()
    };
    let replaced = one.replace(&read, published).map(|read| read.version());
    drop(one);
    let (mut next, _) = gated_client(&lock).unwrap();
    let reread = next
        .read::<ShardRecord>(key)
        .map(|read| (read.version(), read.value().checkpoint));
    drop(next);
    drop(lock);
    remove(&state);
    let committed = read.version().next().unwrap();
    assert_eq!(
        (replaced, reread),
        (Ok(committed), Ok((committed, Some(named)))),
        "(a shared client's publish of a checkpoint over the unnamed record it read; the read of that record \
         by the next client to open the store, over the log the publish raised)"
    );
}

#[test]
fn a_joining_shared_open_whose_look_fails_returns_its_refusal_and_leaves_the_registry_free() {
    run_body(
        "soak::store::tests::a_joining_shared_open_whose_look_fails_returns_its_refusal_and_leaves_the_registry_free",
        Duration::from_secs(60),
        || {
            let state = state("shared-join-refused");
            let mut lock = lock(&state);
            volume_session(&mut lock, "vol-0a").unwrap();
            let (live, _) = gated_client(&lock).unwrap();
            let (record, second) = (
                state.join(STORE_DIR).join("shard-1"),
                state.join("second-name"),
            );
            fs::hard_link(&record, &second).unwrap();
            fn watch(free: std::rc::Rc<std::cell::RefCell<Vec<bool>>>) {
                crate::bind::PINNED.set(Some(Box::new(move || {
                    free.borrow_mut().push(SHARED.try_lock().is_ok());
                    watch(free);
                })));
            }
            let free = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            watch(std::rc::Rc::clone(&free));
            let refused = gated_client(&lock).map(drop);
            let pins = free.borrow().len();
            fs::remove_file(&second).unwrap();
            let joined = gated_client(&lock).map(drop);
            drop(crate::bind::PINNED.take());
            let free = free.take();
            drop(live);
            drop(lock);
            remove(&state);
            let linked = refused.is_err_and(|line| line.contains("has more than one hard link"));
            assert_eq!(
                (
                    linked,
                    joined,
                    pins > 0,
                    free.len() > pins,
                    free.contains(&false)
                ),
                (true, Ok(()), true, true, false),
                "(the join over a record with a second name is refused for it; the join behind its removal; \
                 each join pinned an entry; a pin found the registry's lock taken)"
            );
        },
    );
}

#[test]
fn the_shared_registry_keys_a_store_by_its_directory_s_place_and_refuses_a_place_with_no_mount_id()
{
    use crate::bind::UNREPORTED;
    let state = state("shared-place");
    let store = state.join(STORE_DIR);
    DirBuilder::new().mode(0o700).create(&store).unwrap();
    let owner = fs::metadata(&store).unwrap().uid();
    let dir = HeldDir::open(&store).unwrap();
    UNREPORTED.set(libc::STATX_MNT_ID);
    let unplaced = Shared::over(dir.clone(), owner)
        .map(drop)
        .map_err(Unopened::text);
    UNREPORTED.set(0);
    let opened = |dir: HeldDir| Shared::over(dir, owner).map_err(Unopened::text).unwrap();
    let ((first, _), (second, _)) = (opened(dir.clone()), opened(dir));
    let one = Arc::ptr_eq(first.0.as_ref().unwrap(), second.0.as_ref().unwrap());
    drop((first, second));
    remove(&state);
    assert_eq!(
        unplaced,
        Err(format!(
            "soak store: {}",
            io::Error::from(io::ErrorKind::Unsupported)
        )),
        "an answer that holds no mount ID keys no store"
    );
    assert!(one, "two opens of one place share one store");
}

/// The names of `dir`'s entries, in name order.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// A reset empties the store's records and its watermark and the volume's local records, the authority record
/// with its staging entry, a retained refusal and a single-reach hold, and it keeps the host key, the
/// assignment, the mappings, the mark of the boot, the owner lock's file and an entry it does not know. It
/// seeds nothing: the store
/// directory stands empty, and the next run over the directory is a first run at session epoch 2. A second
/// reset removes nothing and still syncs the store directory at its end, which covers a sync that an earlier
/// reset stopped ahead of.
#[test]
fn a_reset_empties_the_volume_s_records_keeps_the_host_s_identity_and_seeds_nothing() {
    let state = state("reset");
    let mut lock = lock(&state);
    for _ in 0..2 {
        volume_session(&mut lock, "vol-0a").unwrap();
    }
    let kept = [
        "assignment",
        "cell-unstopped",
        "host.key",
        "mappings",
        "principals.1",
    ];
    let local = [
        "authority",
        "authority-refused-0a1b",
        "authority-unconfirmed-0a1b",
        "authority.tmp",
    ];
    for name in kept.iter().chain(&local) {
        fs::write(state.join(name), name).unwrap();
    }
    let store = state.join(STORE_DIR);
    assert_eq!(names(&store), ["page-1-0", "shard-1", "watermark"]);
    let (removed, reached) = scripted_run(&[], |_| {}, || emptied(&mut lock, &[]));
    assert_eq!(removed, Ok(7));
    let syncs_and_removals = |reached: &[(RecordStep, Option<Scripted>)]| -> String {
        (reached.iter())
            .filter_map(|(step, _)| match step {
                RecordStep::Unlink => Some('u'),
                RecordStep::DirectorySync => Some('s'),
                _ => None,
            })
            .collect()
    };
    // The removals and the directory syncs in the order they ran: the sync of the store directory's own
    // admission; the first removal and the sync behind it; the second removal; the four local records, each
    // with its sync; and a sync ahead of the last entry's removal and one behind it.
    assert_eq!(syncs_and_removals(&reached), "susuusususussus");
    assert_eq!(names(&store), [""; 0]);
    let mut stands: Vec<&str> = kept.to_vec();
    stands.extend(["bind.lock", STORE_DIR]);
    stands.sort_unstable();
    assert_eq!(names(&state), stands);
    for name in kept {
        assert_eq!(fs::read(state.join(name)).unwrap(), name.as_bytes());
    }
    // A second reset finds an empty store directory: it removes nothing, and behind the sync of its own
    // admission it syncs the store directory at its end.
    let (again, reached) = scripted_run(&[], |_| {}, || emptied(&mut lock, &[]));
    assert_eq!(again, Ok(0), "a second reset");
    assert_eq!(syncs_and_removals(&reached), "ss", "a second reset");
    let first = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!(first.epoch().get(), 2, "a first run behind the reset");
    drop(lock);
    for name in kept {
        fs::remove_file(state.join(name)).unwrap();
    }
    remove(&state);
}

/// If a mount comparison fails, reset reports the entry name and the mount read error before any unlink.
#[test]
fn a_reset_refuses_an_entry_whose_mount_comparison_fails_and_removes_nothing() {
    let unread = |name: &str| {
        format!(
            "the mount of the file {name} or of its directory could not be read: Too many open files (os error \
             24); {UNPLACED}"
        )
    };
    for (case, stored) in [
        ("reset-store-entry-unplaced", true),
        ("reset-local-record-unplaced", false),
    ] {
        let state = state(case);
        let mut lock = lock(&state);
        match stored {
            true => drop(volume_session(&mut lock, "vol-0a").unwrap()),
            false => drop(store_dir(&lock).unwrap()),
        }
        fs::write(state.join("authority"), b"a local record").unwrap();
        let store = state.join(STORE_DIR);
        let stood = [contents(&store), contents(&state)];
        let lines: Vec<String> = match stored {
            true => (names(&store).iter())
                .map(|name| {
                    format!(
                        "soak store: the entry {name:?} cannot be held to the store directory's mount, and \
                         nothing is removed: {}",
                        unread(name)
                    )
                })
                .collect(),
            false => vec![format!(
                "local records: the entry \"authority\" cannot be held to the state directory's mount, and \
                 nothing is removed: {}",
                unread("authority")
            )],
        };
        crate::bind::UNREAD.set(Some(libc::EMFILE));
        let (refused, reached) = scripted_run(&[], |_| {}, || emptied(&mut lock, &[]));
        let compared = crate::bind::UNREAD.take().is_none();
        let removals = (reached.iter())
            .filter(|(step, _)| *step == RecordStep::Unlink)
            .count();
        let stands = [contents(&store), contents(&state)] == stood;
        let control = emptied(&mut lock, &[]);
        drop(lock);
        remove(&state);
        assert_eq!(
            (
                refused.is_err_and(|line| lines.contains(&line)),
                compared,
                removals,
                stands
            ),
            (true, true, 0, true),
            "{case}: (the reset ends with the entry named and its mount's read error, the reset's pin of the \
             entry took the fault, the unlinks reached, every entry holds its bytes)"
        );
        assert_eq!(
            control,
            Ok(if stored { 4 } else { 1 }),
            "{case}: the control reset removes the store's entries and the local record"
        );
    }
}

/// A reset removes records alone: a directory among the store directory's entries refuses it, and every
/// record, the watermark and the local records stand as they stood. So does a link under a local record's
/// name in the state directory, which an operator placed there: the reset removes no record of the store,
/// and the link and the file it names stand as they were.
#[test]
fn a_reset_refuses_an_entry_of_the_store_directory_that_is_no_regular_file_and_removes_nothing() {
    let state = state("reset-kind");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    fs::write(state.join("authority"), b"record").unwrap();
    let store = state.join(STORE_DIR);
    fs::create_dir(store.join("below")).unwrap();
    let records =
        || ["page-1-0", "shard-1", "watermark"].map(|name| fs::read(store.join(name)).unwrap());
    let before = records();
    let refused = emptied(&mut lock, &[]).unwrap_err();
    assert!(refused.contains("\"below\""), "{refused}");
    assert_eq!(names(&store), ["below", "page-1-0", "shard-1", "watermark"]);
    assert_eq!(records(), before, "no record's bytes changed");
    assert_eq!(fs::read(state.join("authority")).unwrap(), b"record");
    fs::remove_dir(store.join("below")).unwrap();
    let (link, target) = (state.join("authority-refused-0a1b"), state.join("kept"));
    fs::write(&target, b"an operator's file").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let refused = emptied(&mut lock, &[]).unwrap_err();
    let words = "the entry \"authority-refused-0a1b\" of the state directory is no regular file";
    assert!(refused.contains(words), "{refused}");
    assert_eq!(names(&store), ["page-1-0", "shard-1", "watermark"]);
    assert_eq!(records(), before, "no record's bytes changed");
    assert_eq!(fs::read(state.join("authority")).unwrap(), b"record");
    assert_eq!(fs::read_link(&link).unwrap(), target, "the link stands");
    assert_eq!(fs::read(&target).unwrap(), b"an operator's file");
    fs::remove_file(&link).unwrap();
    fs::remove_file(&target).unwrap();
    fs::remove_file(state.join("authority")).unwrap();
    drop(lock);
    remove(&state);
}

/// A reset removes a staged spelling of the authority record's name only where the name is plain ASCII, as
/// its text lists the spellings. A regular file whose name holds a byte outside ASCII within the staging
/// suffix or behind it is no local record: the record writer's reservation of
/// staging names matches such a name through the bytes it drops, which keeps a writer off it, and the reset
/// leaves it byte for byte. The authority record, its staging entry and the staged spellings of plain ASCII
/// beside them go, so a reset that removed no local record at all does not pass.
#[test]
fn a_reset_leaves_a_name_with_a_byte_outside_ascii_in_its_staged_spelling_standing() {
    let state = state("reset-spelled");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let stands = [
        "authority.tm\u{e9}p",
        "authority.tmp\u{e9}",
        "authority.t\u{ad}mp",
    ];
    let goes = ["authority", "authority.tmp", "authority.TMP."];
    for name in stands.iter().chain(&goes) {
        fs::write(state.join(name), name).unwrap();
    }
    // The wider reservation stands for a writer: each of the names is a staging name to it.
    for name in stands {
        let reserved = crate::bind::check_record_name(std::ffi::OsStr::new(name));
        assert!(reserved.is_err(), "{name:?} is reserved for staging");
    }
    let store = state.join(STORE_DIR);
    assert_eq!(names(&store), ["page-1-0", "shard-1", "watermark"]);
    assert_eq!(
        emptied(&mut lock, &[]),
        Ok(6),
        "three records and three local"
    );
    assert_eq!(names(&store), [""; 0]);
    for name in stands {
        let bytes = fs::read(state.join(name)).ok();
        assert_eq!(bytes.as_deref(), Some(name.as_bytes()), "{name:?} stands");
    }
    for name in goes {
        assert!(!state.join(name).exists(), "{name:?} is removed");
    }
    drop(lock);
    for name in stands {
        fs::remove_file(state.join(name)).unwrap();
    }
    remove(&state);
}

/// Over a store whose shard record stands, a reset leaves that record as the guard of every cut behind its
/// first removal: the
/// watermark goes first and the shard record last, behind the local records, of which the authority record
/// goes ahead of what was retained for it. A reset stopped at its first removal removed nothing, and the
/// open takes the store as it took it before. Where no shard record stands, the watermark goes last, which the
/// order's rows hold and no cut on disk: such a store guards a cut only where its watermark holds the
/// shard's mark. The order
/// tells a record by what its exact name resolves to, so each row gives the place of the listed entry that
/// the shard record's name and the watermark's resolve to. The rows of mixed case are a directory that folds
/// ASCII case, where the one listed spelling is the record and the look resolves to it; on a directory that
/// does not fold case the same spelling is a stray that no look resolves to, which the case of a stray
/// holds on disk. A reset
/// whose second removal fails leaves a shard record with no watermark, which the store's open refuses; one
/// that fails at the authority record or at a retained refusal leaves the shard record standing; each error
/// names the entry it stopped at, and a further reset completes it, behind which the next run is a first run.
#[test]
fn a_reset_cut_behind_its_first_removal_over_a_shard_record_leaves_a_store_the_open_refuses_until_it_completes()
 {
    let listed = [
        "page-1-0",
        "shard-1",
        "volume-vol-0a",
        "watermark",
        "shard-2",
    ];
    // An entry's device and inode in the rows: its place in the listing.
    let file = |at: usize| (0, at as u64);
    let ends = |listed: &[&str], shard: Option<usize>, watermark: Option<usize>| {
        let mut order: Vec<std::ffi::OsString> = listed.iter().map(Into::into).collect();
        let files: Vec<(u64, u64)> = (0..listed.len()).map(file).collect();
        reset_order(&mut order, &files, shard.map(file), watermark.map(file)).unwrap();
        assert_eq!(order.len(), listed.len());
        let text = |name: &std::ffi::OsString| name.to_str().unwrap().to_owned();
        (text(&order[0]), text(&order[listed.len() - 1]))
    };
    let name = str::to_owned;
    assert_eq!(
        ends(&listed, Some(1), Some(3)),
        (name("watermark"), name("shard-1"))
    );
    let folded = ["page-1-0", "SHARD-1", "Watermark"];
    assert_eq!(
        ends(&folded, Some(1), Some(2)),
        (name("Watermark"), name("SHARD-1"))
    );
    let unmarked = ["shard-1", "page-1-0"];
    assert_eq!(
        ends(&unmarked, Some(0), None).1,
        "shard-1",
        "a shard record alone"
    );
    let shardless = ["watermark", "page-1-0", "shard-2"];
    assert_eq!(
        ends(&shardless, None, Some(0)).1,
        "watermark",
        "no record of the shard"
    );

    let state = state("reset-cut");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let store = state.join(STORE_DIR);
    let local = ["authority", "authority-refused-0a1b"];
    for name in local {
        fs::write(state.join(name), name).unwrap();
    }
    let (pass, fail) = (Scripted::Pass, Scripted::Errno(libc::EIO));
    let unlink = RecordStep::Unlink;
    // A reset stopped at its first removal, the watermark's, removed nothing, and the open takes the store
    // as it took it before the reset.
    let (cut, _) = scripted_run(&[(unlink, fail)], |_| {}, || emptied(&mut lock, &[]));
    let cut = cut.unwrap_err();
    assert!(
        cut.contains("the entry \"watermark\" is not removed"),
        "{cut}"
    );
    assert_eq!(
        names(&store),
        ["page-1-0", "shard-1", "watermark"],
        "nothing is removed"
    );
    let taken = volume_session(&mut lock, "vol-0a").map(|session| session.get());
    assert!(
        taken.is_ok(),
        "the open takes the store a reset left at its first removal: {taken:?}"
    );
    // Each row: the removals that pass ahead of the one that fails, the entry the error names, and what
    // stands behind the cut in the store directory and of the local records.
    type Row<'r> = (usize, &'r str, &'r [&'r str], &'r [&'r str]);
    let rows: [Row<'_>; 3] = [
        (1, "page-1-0", &["page-1-0", "shard-1"], &local),
        (1, "authority", &["shard-1"], &local),
        (1, "authority-refused-0a1b", &["shard-1"], &local[1..]),
    ];
    for (passes, stopped, stored, kept) in rows {
        let mut outcomes = vec![(unlink, pass); passes];
        outcomes.push((unlink, fail));
        let (cut, _) = scripted_run(&outcomes, |_| {}, || emptied(&mut lock, &[]));
        let cut = cut.unwrap_err();
        assert!(
            cut.contains(&format!("the entry {stopped:?} is not removed")),
            "{cut}"
        );
        assert_eq!(names(&store), stored, "{stopped}");
        for name in local {
            assert_eq!(
                state.join(name).exists(),
                kept.contains(&name),
                "{stopped}: {name}"
            );
        }
        let refused = volume_session(&mut lock, "vol-0a").unwrap_err();
        assert!(refused.contains("watermark"), "{stopped}: {refused}");
        assert_eq!(names(&store), stored, "{stopped}: the open writes nothing");
    }
    assert_eq!(emptied(&mut lock, &[]), Ok(2), "the reset completes");
    assert_eq!(names(&store), [""; 0]);
    let first = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!(first.epoch().get(), 2, "a first run behind the reset");
    drop(lock);
    remove(&state);
}

/// The order's rows that no directory of this host gives: a stray under another ASCII case of a record's
/// name goes ahead of the record the look resolved to, wherever the listing holds it; with neither name
/// resolved the entries keep the listing's order; of two listed names of one file the one under the exact
/// name is the record; a name that resolves to a file the listing does not hold is refused, and so is one
/// that resolves to a file two listed entries are, neither under the exact name, with each entry named and
/// no name moved.
#[test]
fn a_reset_s_order_tells_a_record_by_what_its_exact_name_resolves_to_and_refuses_what_the_listing_does_not_tell()
 {
    let file = |at: usize| (7, at as u64);
    let ordered = |listed: &[&str], files: &[(u64, u64)], shard, watermark| {
        let mut order: Vec<std::ffi::OsString> = listed.iter().map(Into::into).collect();
        let text = |name: std::ffi::OsString| name.into_string().unwrap();
        reset_order(&mut order, files, shard, watermark)
            .map(|()| order.into_iter().map(text).collect::<Vec<String>>())
    };
    let apart = |listed: &[&str], shard: Option<usize>, watermark: Option<usize>| {
        let files: Vec<(u64, u64)> = (0..listed.len()).map(file).collect();
        ordered(listed, &files, shard.map(file), watermark.map(file))
    };
    let stray_last = ["watermark", "page-1-0", "shard-1", "SHARD-1", "Watermark"];
    assert_eq!(
        apart(&stray_last, Some(2), Some(0)).unwrap(),
        ["watermark", "page-1-0", "SHARD-1", "Watermark", "shard-1"],
        "a stray of each record, listed behind both"
    );
    let shardless = ["watermark", "WATERMARK", "Shard-1"];
    assert_eq!(
        apart(&shardless, None, Some(0)).unwrap(),
        ["WATERMARK", "Shard-1", "watermark"],
        "no shard record, and a stray of each name"
    );
    // The same strays listed ahead of the records they spell: the order is the look's and not the listing's.
    let stray_first = ["Watermark", "SHARD-1", "page-1-0", "shard-1", "watermark"];
    assert_eq!(
        apart(&stray_first, Some(3), Some(4)).unwrap(),
        ["watermark", "Watermark", "SHARD-1", "page-1-0", "shard-1"],
        "a stray of each record, listed ahead of both"
    );
    let shardless_first = ["Shard-1", "WATERMARK", "watermark"];
    assert_eq!(
        apart(&shardless_first, None, Some(2)).unwrap(),
        shardless_first,
        "no shard record, and a stray of each name listed ahead of the watermark"
    );
    let unread = ["Shard-1", "page-1-0", "WATERMARK"];
    assert_eq!(
        apart(&unread, None, None).unwrap(),
        unread,
        "neither name resolves"
    );
    // Two listed names of one file: the look tells the one under the exact name.
    let linked = ["second", "shard-1", "watermark"];
    let files = [file(1), file(1), file(2)];
    assert_eq!(
        ordered(&linked, &files, Some(file(1)), Some(file(2))).unwrap(),
        ["watermark", "second", "shard-1"]
    );
    let unlisted = ordered(&["watermark"], &[file(0)], Some(file(9)), Some(file(0)));
    assert_eq!(
        unlisted.unwrap_err(),
        "soak store: the name \"shard-1\" resolves to an entry that the store directory's listing does not hold, and nothing is removed"
    );
    let untold = ["SHARD-1", "second", "watermark"];
    assert_eq!(
        ordered(&untold, &files, Some(file(1)), Some(file(2))).unwrap_err(),
        "soak store: the name \"shard-1\" resolves to one file that the entries [\"SHARD-1\", \"second\"] all are, none of them under that name, and nothing is removed"
    );
    let untold = ["shard-1", "Watermark", "second"];
    let files = [file(0), file(4), file(4)];
    assert_eq!(
        ordered(&untold, &files, Some(file(0)), Some(file(4))).unwrap_err(),
        "soak store: the name \"watermark\" resolves to one file that the entries [\"Watermark\", \"second\"] all are, none of them under that name, and nothing is removed"
    );
}

/// Plants a regular file in the store directory `store` under another ASCII case of `record`'s name, in a
/// place where the directory's listing gives it behind `record`, and returns its name. An order that ranks
/// a record by its spelling in any ASCII case keeps the last such entry of the listing, so a stray placed
/// there is the entry that order keeps. A directory lists by its own rule: the first spelling the listing
/// gives behind the record is taken, and where it gives none there, the record is written anew behind the
/// stray, with the bytes and the mode it had.
///
/// # Panics
///
/// On a directory that folds case, where another spelling of the name is the record itself, and where no
/// placement lists a stray behind the record.
fn stray_listed_behind(store: &Path, record: &str) -> String {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let behind = |stray: &str| {
        let listed: Vec<String> = fs::read_dir(store)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        let place = |name: &str| listed.iter().position(|listed| listed == name).unwrap();
        place(stray) > place(record)
    };
    let letters: Vec<usize> = (0..record.len())
        .filter(|at| record.as_bytes()[*at].is_ascii_lowercase())
        .collect();
    let spelled = |mask: usize| -> String {
        let raised = |at: usize| {
            (letters.iter().position(|letter| *letter == at))
                .is_some_and(|bit| mask >> bit & 1 == 1)
        };
        (record.char_indices())
            .map(|(at, letter)| match raised(at) {
                true => letter.to_ascii_uppercase(),
                false => letter,
            })
            .collect()
    };
    for mask in 1..1 << letters.len() {
        let stray = spelled(mask);
        assert!(
            fs::symlink_metadata(store.join(&stray)).is_err(),
            "the case needs a directory that does not fold case: {stray:?} resolves"
        );
        fs::write(store.join(&stray), b"a stray").unwrap();
        if behind(&stray) {
            return stray;
        }
        fs::remove_file(store.join(&stray)).unwrap();
    }
    let stray = spelled(1);
    fs::write(store.join(&stray), b"a stray").unwrap();
    let bytes = fs::read(store.join(record)).unwrap();
    fs::remove_file(store.join(record)).unwrap();
    let mut anew = (fs::OpenOptions::new().write(true).create_new(true))
        .mode(0o600)
        .open(store.join(record))
        .unwrap();
    anew.write_all(&bytes).unwrap();
    assert!(
        behind(&stray),
        "the directory lists no spelling of {record:?} behind it"
    );
    stray
}

/// A reset that is stopped at the removal of its last entry, over a store directory that holds a stray:
/// a regular file under another ASCII case of a record's name. With `lone` the stray stands under that
/// name, a spelling of a record that does not stand; without it the stray is a spelling of `record`, listed
/// behind `record`. With `shard`, the
/// store holds the shard record and a watermark with the shard's mark; without it, the shard record is
/// taken away first, which leaves a store the open refuses with `refusal` before the reset as well. Every
/// removal ahead of the last entry passes. The session's open and the gated client's open then refuse the
/// store, the first with `refusal`: the entry that
/// stands is `record` under its exact name, and the stray went with the other entries. A further reset
/// completes, and the next run is a first run.
fn stray_cut(shard: bool, lone: Option<&str>, record: &str, refusal: &str) {
    let state = state(&format!("reset-stray-{}", lone.unwrap_or(record)));
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let store = state.join(STORE_DIR);
    if !shard {
        fs::remove_file(store.join("shard-1")).unwrap();
        let before = volume_session(&mut lock, "vol-0a").unwrap_err();
        assert!(before.contains(refusal), "before the reset: {before}");
    }
    // The watermark stands in every store of these cases: a directory that folds case resolves another
    // spelling of its name.
    assert!(
        fs::symlink_metadata(store.join("WATERMARK")).is_err(),
        "the case needs a directory that does not fold case: \"WATERMARK\" resolves beside the watermark"
    );
    let stray = match lone {
        Some(lone) => {
            fs::write(store.join(lone), b"a stray").unwrap();
            lone.to_owned()
        }
        None => stray_listed_behind(&store, record),
    };
    let mut outcomes = vec![(RecordStep::Unlink, Scripted::Pass); names(&store).len() - 1];
    outcomes.push((RecordStep::Unlink, Scripted::Errno(libc::EIO)));
    let (cut, _) = scripted_run(&outcomes, |_| {}, || emptied(&mut lock, &[]));
    let cut = cut.unwrap_err();
    let stands = names(&store);
    let refused = match volume_session(&mut lock, "vol-0a") {
        Err(refused) => refused,
        Ok(session) => panic!(
            "the open took the store a reset left at its cut, with {stands:?} standing, for a run at session epoch {}; the reset ended: {cut}",
            session.epoch().get()
        ),
    };
    assert!(refused.contains(refusal), "{refused}");
    let gated = match gated_client(&lock).map(drop) {
        Err(gated) => gated,
        Ok(()) => panic!(
            "the gated client's open took the store a reset left at its cut, with {stands:?} standing"
        ),
    };
    assert!(gated.contains(refusal), "the gated client's open: {gated}");
    assert!(
        cut.contains(&format!("the entry {record:?} is not removed")),
        "with the stray {stray:?}: {cut}"
    );
    assert_eq!(stands, [record], "the stray {stray:?} went ahead");
    assert_eq!(names(&store), [record], "neither open writes anything");
    assert_eq!(emptied(&mut lock, &[]), Ok(1), "the reset completes");
    assert_eq!(names(&store), [""; 0]);
    let first = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!(first.epoch().get(), 2, "a first run behind the reset");
    let opened = gated_client(&lock).map(drop);
    assert_eq!(
        opened,
        Ok(()),
        "the gated client opens the store of the first run behind the reset"
    );
    drop(lock);
    remove(&state);
}

/// On a directory that does not fold case, a regular file under another ASCII case of the shard record's
/// name is a stray that no open reads. A reset that stops ahead of its last entry leaves the shard record
/// and not the stray, so the next open refuses the store for its lost watermark, as it refuses every cut of
/// a reset. An order that keeps the last spelling of the record's name leaves the stray alone, and the open
/// takes that store for a first run.
#[test]
fn a_reset_cut_ahead_of_its_last_entry_leaves_the_shard_record_and_no_stray_of_its_name_for_the_open_to_refuse()
 {
    stray_cut(true, None, "shard-1", "watermark");
}

/// The store's one holder is the host of [`HOST`], the number a reader inside the crate takes with no store
/// opened: over a store a first run made, the test build's gated client hands its holder that host. A gated
/// client that handed its holder another host than the number fails here.
#[test]
fn the_gated_client_hands_its_holder_the_host_of_the_store_s_host_number() {
    let state = state("holder-host");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let (client, (_, named, _)) = gated_client(&lock).unwrap();
    drop(client);
    assert_eq!(named, Host::new(HOST).expect("a nonzero host number"));
    drop(lock);
    remove(&state);
}

/// The same over a store with no shard record, whose watermark holds the shard's mark: the open refuses it
/// before the reset, and a reset that stops ahead of its last entry leaves the watermark and not a stray of
/// its name, so the open refuses it still.
#[test]
fn a_reset_cut_over_a_store_with_no_shard_record_leaves_the_watermark_and_no_stray_of_its_name_for_the_open_to_refuse()
 {
    stray_cut(
        false,
        None,
        "watermark",
        "shard 1 is absent while the watermark holds its mark",
    );
}

/// A store with no shard record, a watermark that holds the shard's mark and a lone file under an upper-case
/// spelling of the shard record's name: no open reads that file, so the watermark is the entry a reset keeps
/// last, wherever the directory lists the two. An order that takes the spelling for a standing shard record
/// removes the watermark first and keeps the stray, and the open takes what its cut leaves for a first run.
#[test]
fn a_reset_cut_over_a_marked_watermark_beside_a_stray_of_the_shard_record_s_name_leaves_the_watermark_for_the_open_to_refuse()
 {
    stray_cut(
        false,
        Some("SHARD-1"),
        "watermark",
        "shard 1 is absent while the watermark holds its mark",
    );
}

/// A complete first coverage page as the session's create of the shard writes it: the empty page at its
/// first version, in the file's first slot.
fn empty_first_page() -> Vec<u8> {
    use crate::failover::records::CoveragePage;
    let item = Item {
        version: Version::FIRST,
        value: CoveragePage::default().encode(),
    };
    slot(0, &item)
}

/// The empty first page as a build of page format 1 created it, at its first version in the file's first slot.
fn empty_first_page_of_format_1() -> Vec<u8> {
    let item = Item {
        version: Version::FIRST,
        value: crate::storage::store_tests::stored_page(1, 0, false, &[]),
    };
    slot(0, &item)
}

/// Writes the first coverage page's file in the store directory `store` with `bytes` and exactly `mode`.
fn plant_first_page(store: &Path, bytes: &[u8], mode: u32) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let path = store.join("page-1-0");
    let mut page = (fs::OpenOptions::new().write(true).create_new(true))
        .mode(0o600)
        .open(&path)
        .unwrap();
    page.write_all(bytes).unwrap();
    page.set_permissions(fs::Permissions::from_mode(mode))
        .unwrap();
}

/// A locked state directory whose store holds no shard record and a watermark with no mark, as a first run
/// leaves when it stops ahead of its shard create.
fn shardless(name: &str) -> (PathBuf, Held) {
    let state = state(name);
    let lock = lock(&state);
    let (dir, _) = store_dir(&lock).unwrap();
    FileLog::new(dir.at("watermark"))
        .unwrap()
        .record(&Watermark::default())
        .unwrap();
    (state, lock)
}

/// Each entry of `dir` in name order with its bytes, or with none for an entry that takes no open for reading.
fn contents(dir: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    let read = |name: String| {
        let bytes = fs::read(dir.join(&name)).ok();
        (name, bytes)
    };
    names(dir).into_iter().map(read).collect()
}

/// A reset with a stop set behind its first removal: the first removal passes and the second fails. Returns
/// how the reset ended and whether it reached a removal.
fn reset_stopped_behind_its_first_removal(lock: &mut Held) -> (Result<usize, String>, bool) {
    use crate::bind::record_step::{SCRIPT, Script};
    SCRIPT.set(Some(Script {
        outcomes: vec![
            (RecordStep::Unlink, Scripted::Pass),
            (RecordStep::Unlink, Scripted::Errno(libc::EIO)),
        ],
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let ended = emptied(lock, &[]);
    let script = SCRIPT.take().expect("the script this case set");
    let removal = (script.reached.iter()).any(|(step, _)| *step == RecordStep::Unlink);
    (ended, removal)
}

/// Over a store with no shard record and an unmarked watermark, beside standing local records, the next open
/// refuses the store for `entry` alone, which `plant` places and whose path it returns: the session's open
/// refuses with `refusal`, and with `both` the gated client's open does too. The reset's order would remove
/// that entry ahead of the local records, so a reset stopped behind its first removal would leave a store the
/// open takes for a first run beside a local record. The reset refuses the plan instead: it reaches no
/// removal, every entry of both directories stands, each entry of the store directory with the bytes it
/// held, its line names the entry, and the open that refused before still refuses, writing nothing. With
/// the entry taken away by `leaves`, as the line says, the reset completes and the next run is a first run.
fn plan_refused_then(
    name: &str,
    plant: impl FnOnce(&Path, &Path) -> PathBuf,
    entry: &str,
    (refusal, both): (&str, bool),
    leaves: impl FnOnce(&Path),
) -> String {
    let (state, mut lock) = shardless(name);
    let store = state.join(STORE_DIR);
    let planted = plant(&state, &store);
    let before = volume_session(&mut lock, "vol-0a").unwrap_err();
    assert!(before.contains(refusal), "before the reset: {before}");
    let stood = [names(&store), names(&state)];
    let held = contents(&store);
    let (ended, removal) = reset_stopped_behind_its_first_removal(&mut lock);
    let stands = [names(&store), names(&state)];
    let kept = contents(&store);
    let refused = match volume_session(&mut lock, "vol-0a") {
        Err(refused) => refused,
        Ok(session) => panic!(
            "the open took the store a reset left at its stop, with {stands:?} standing, for a run at session epoch {}; the reset ended: {ended:?}",
            session.epoch().get()
        ),
    };
    assert!(refused.contains(refusal), "behind the reset: {refused}");
    if both {
        let gated = gated_client(&lock).map(drop).unwrap_err();
        assert!(gated.contains(refusal), "the gated client's open: {gated}");
    }
    let ended = ended.unwrap_err();
    assert!(
        ended.starts_with("soak store: with no shard record the next open refuses this store for ")
            && ended.contains(entry)
            && ended.contains("so nothing is removed"),
        "{ended}"
    );
    assert!(!removal, "the refused plan reached no removal");
    assert_eq!(stands, stood, "every entry stands");
    assert!(
        kept == held,
        "the refused reset left an entry of the store directory with other bytes"
    );
    assert_eq!([names(&store), names(&state)], stood, "no open writes");
    leaves(&planted);
    let left = names(&store).len() + names(&state).len() - ["bind.lock", STORE_DIR].len();
    assert_eq!(emptied(&mut lock, &[]), Ok(left), "the reset completes");
    assert_eq!(names(&store), [""; 0]);
    let first = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!(first.epoch().get(), 2, "a first run behind the reset");
    drop(lock);
    remove(&state);
    ended
}

/// [`plan_refused_then`] with the entry removed by hand.
fn plan_refused(
    name: &str,
    plant: impl FnOnce(&Path, &Path) -> PathBuf,
    entry: &str,
    refusal: (&str, bool),
) -> String {
    plan_refused_then(name, plant, entry, refusal, |planted| {
        fs::remove_file(planted).unwrap();
    })
}

/// A second name of the watermark's file, for which both opens refuse the store: in the store directory,
/// where the reset's order removes it first, and under the authority record's name in the state directory,
/// where it goes ahead of what was retained for the record. Each is refused as a plan, with nothing removed.
#[test]
fn a_reset_over_a_store_with_no_shard_record_refuses_a_plan_that_removes_a_second_name_of_the_watermark()
 {
    let linked = ("remove its other names", true);
    let stored = |state: &Path, store: &Path| {
        fs::write(state.join("authority"), b"a local record").unwrap();
        let second = store.join("watermark-2");
        fs::hard_link(store.join("watermark"), &second).unwrap();
        second
    };
    plan_refused(
        "reset-plan-stored",
        stored,
        "the entry \"watermark-2\" of the store directory",
        linked,
    );
    let recorded = |state: &Path, store: &Path| {
        let retained = state.join("authority-refused-0a1b");
        fs::write(retained, b"a retained refusal").unwrap();
        let second = state.join("authority");
        fs::hard_link(store.join("watermark"), &second).unwrap();
        second
    };
    plan_refused(
        "reset-plan-recorded",
        recorded,
        "the entry \"authority\" of the state directory",
        linked,
    );
}

#[test]
fn a_reset_refused_over_a_kept_staging_entry_removes_nothing_and_takes_the_entry_moved_aside_by_its_bytes()
 {
    use std::os::unix::ffi::OsStrExt;
    let rows: [(&str, &[u8], &str); 2] = [
        (
            "reset-kept-shard",
            b"shard-1.tmp",
            "of a record its first run creates",
        ),
        ("reset-kept-bytes", b"watermark.t\xffmp", "of its watermark"),
    ];
    let entries = |dir: &Path| {
        let held = |entry: std::io::Result<fs::DirEntry>| {
            let entry = entry.unwrap();
            (entry.file_name(), fs::read(entry.path()).ok())
        };
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(held).collect();
        entries.sort();
        entries
    };
    for (name, kept, what) in rows {
        let (state, mut lock) = shardless(name);
        let store = state.join(STORE_DIR);
        fs::write(state.join("authority"), b"a local record").unwrap();
        let kept = std::ffi::OsStr::from_bytes(kept);
        staged(&store.join(kept), b"a cut record");
        let before = volume_session(&mut lock, "vol-0a").map(drop);
        assert!(before.is_err(), "{name}: the open over the kept entry");
        let stood = [entries(&store), entries(&state)];
        let (ended, removal) = reset_stopped_behind_its_first_removal(&mut lock);
        let refused = ended.unwrap_err();
        assert!(
            refused.contains(what) && refused.contains("so nothing is removed"),
            "{name}: {refused}"
        );
        assert!(!removal, "{name}: the refused reset reached no removal");
        assert_eq!(
            [entries(&store), entries(&state)],
            stood,
            "{name}: every entry of the store and of the state directory stands with its bytes"
        );
        let mut aside = kept.to_owned();
        aside.push(".legacy");
        fs::rename(store.join(kept), store.join(&aside)).unwrap();
        let run = volume_session(&mut lock, "vol-0a").unwrap();
        assert_eq!(run.epoch().get(), 2, "{name}: a first run behind the move");
        assert_eq!(
            fs::read(state.join("authority")).unwrap(),
            b"a local record",
            "{name}: the local record stands whole beside the run"
        );
        let left = fs::read_dir(&store).unwrap().count() + 1;
        assert_eq!(
            emptied(&mut lock, &[]),
            Ok(left),
            "{name}: the reset behind the run"
        );
        assert_eq!(entries(&store), [], "{name}: the moved entry is gone");
        assert!(!state.join("authority").exists(), "{name}");
        drop(lock);
        remove(&state);
    }
}

/// A first coverage page that the session's create of the shard refuses: one whose contents hold no slot,
/// and a complete empty page at its first version whose mode is not the owner's 0600, which a create under
/// a mask that takes the owner's write bit publishes. The session's open refuses the store for the page, the
/// reset's order removes the page first, and the reset refuses the plan with nothing removed.
#[test]
fn a_reset_over_a_store_with_no_shard_record_refuses_a_plan_that_removes_a_first_page_the_create_refuses()
 {
    let unsent = ("soak store: Refused(Unsent)", false);
    let page = "its first coverage page \"page-1-0\"";
    let malformed = |state: &Path, store: &Path| {
        fs::write(state.join("authority"), b"a local record").unwrap();
        plant_first_page(store, &[0xff; 64], 0o600);
        store.join("page-1-0")
    };
    let ended = plan_refused("reset-plan-malformed", malformed, page, unsent);
    let removal = ": remove that page, with no owner started over the store meanwhile, and run the reset again";
    assert!(
        ended.ends_with(removal),
        "a page that does not load: {ended}"
    );
    let closed = |state: &Path, store: &Path| {
        fs::write(state.join("authority"), b"a local record").unwrap();
        plant_first_page(store, &empty_first_page(), 0o400);
        store.join("page-1-0")
    };
    let ended = plan_refused("reset-plan-mode", closed, page, unsent);
    let named = "remove that page, with no owner started over the store meanwhile";
    assert!(ended.contains(named), "a page of mode 0400: {ended}");
}

#[test]
fn a_reset_over_a_store_with_no_shard_record_refuses_a_plan_that_removes_a_staged_watermark_the_open_keeps()
 {
    let kept = ("kept the staging entry \"watermark.tmp\"", false);
    let cut = |state: &Path, store: &Path| {
        fs::write(state.join("authority"), b"a local record").unwrap();
        let stage = store.join("watermark.tmp");
        staged(&stage, b"a cut watermark");
        stage
    };
    plan_refused(
        "reset-plan-staged",
        cut,
        "the staging entry \"watermark.tmp\"",
        kept,
    );
    let spelled = |state: &Path, store: &Path| {
        fs::write(state.join("authority"), b"a local record").unwrap();
        let stage = store.join("WATERMARK.tmp");
        staged(&stage, b"a cut watermark");
        stage
    };
    plan_refused(
        "reset-plan-staged-case",
        spelled,
        "the staging entry \"WATERMARK.tmp\"",
        ("kept the staging entry \"WATERMARK.tmp\"", false),
    );
}

#[test]
fn a_reset_over_a_store_with_no_shard_record_refuses_a_plan_that_removes_a_staged_shard_record_or_first_page()
 {
    let unknown = ("soak store: Unknown", false);
    let shard = |state: &Path, store: &Path| {
        fs::write(state.join("authority"), b"a local record").unwrap();
        plant_first_page(store, &empty_first_page(), 0o600);
        let stage = store.join("shard-1.tmp");
        staged(&stage, b"a cut shard record");
        stage
    };
    plan_refused(
        "reset-plan-staged-shard",
        shard,
        "the staging entry \"shard-1.tmp\"",
        unknown,
    );
    let page = |state: &Path, store: &Path| {
        fs::write(state.join("authority"), b"a local record").unwrap();
        let stage = store.join("page-1-0.tmp");
        staged(&stage, b"a cut page");
        stage
    };
    plan_refused(
        "reset-plan-staged-page",
        page,
        "the staging entry \"page-1-0.tmp\"",
        unknown,
    );
}

#[test]
fn a_reset_whose_look_at_the_watermark_fails_refuses_a_plan_over_a_stage_that_holds_bytes_with_the_read_s_error()
 {
    const CUT: &[u8] = b"a cut watermark";
    const EXACT: &str = "watermark.tmp";
    let unmarked = Watermark::default().encode().unwrap();
    let failed = |name: &str| {
        format!(
            "soak store: the watermark's read failed and told no format version: Input/output error (os error \
             5); with no shard record the staging entry {name:?} of the watermark may be for another build to \
             judge, so nothing is removed: keep both files in place, start no owner over the store, and run the \
             reset again once the watermark reads"
        )
    };
    let removes = |name: &str| {
        format!(
            "soak store: with no shard record the next open refuses this store for the staging entry {name:?} of \
             its watermark, which the sweep of that open keeps; a reset that stopped behind its removal would \
             leave a store the next open takes for a first run beside the volume's local records, so nothing is \
             removed: remove that entry, with no owner started over the store meanwhile, and run the reset again"
        )
    };
    type Fault = &'static std::thread::LocalKey<std::cell::Cell<Option<i32>>>;
    let lookup: Fault = &crate::storage::store::OWNER_ERRNO;
    let read: Fault = &crate::storage::store::READ_ERRNO;
    type Row<'a> = (&'a str, Option<Fault>, bool, &'a str, &'a [u8], bool);
    let rows: [Row<'_>; 12] = [
        ("look-lookup-cut", Some(lookup), false, EXACT, CUT, true),
        ("look-read-cut", Some(read), false, EXACT, CUT, true),
        (
            "look-lookup-unmarked",
            Some(lookup),
            false,
            EXACT,
            &unmarked,
            true,
        ),
        (
            "look-read-unmarked",
            Some(read),
            false,
            EXACT,
            &unmarked,
            true,
        ),
        (
            "look-read-respelled",
            Some(read),
            false,
            "WATERMARK.tmp",
            b"",
            true,
        ),
        (
            "look-read-unmarked-linked",
            Some(read),
            true,
            EXACT,
            &unmarked,
            true,
        ),
        ("look-lookup-empty", Some(lookup), false, EXACT, b"", false),
        ("look-read-empty", Some(read), false, EXACT, b"", false),
        ("look-cut", None, false, EXACT, CUT, true),
        ("look-respelled", None, false, "WATERMARK.tmp", b"", true),
        ("look-unmarked", None, false, EXACT, &unmarked, false),
        ("look-empty", None, false, EXACT, b"", false),
    ];
    for (case, fault, linked, name, stage, refused) in rows {
        let (state, mut lock) = shardless(case);
        let store = state.join(STORE_DIR);
        fs::write(state.join("authority"), b"a local record").unwrap();
        if linked {
            fs::hard_link(store.join("watermark"), state.join("second-name")).unwrap();
        }
        staged(&store.join(name), stage);
        let stood = [contents(&store), contents(&state)];
        if let Some(fault) = fault {
            fault.set(Some(libc::EIO));
        }
        let (ended, removal) = reset_stopped_behind_its_first_removal(&mut lock);
        let took = fault.is_none_or(|fault| fault.take().is_none());
        let stands = [contents(&store), contents(&state)] == stood;
        drop(lock);
        remove(&state);
        let refusal = refused.then(|| match fault {
            Some(_) => failed(name),
            None => removes(name),
        });
        assert_eq!(
            (took, ended.err().filter(|_| !removal), removal, stands),
            (true, refusal, !refused, refused),
            "{case}: (the look's load took the fault, the line of a plan refused ahead of every removal, the \
             reset reached a removal, every entry holds its bytes)"
        );
    }
}

#[test]
fn a_reset_s_look_at_a_marked_staged_watermark_beside_the_live_log_writes_and_removes_nothing() {
    use crate::bind::record_step::{SCRIPT, Script};
    let marked = include_bytes!("../storage/store/fixtures/watermark-v2.marks");
    let (state, mut lock) = shardless("reset-plan-unwritten");
    let store = state.join(STORE_DIR);
    fs::write(state.join("authority"), b"a local record").unwrap();
    plant_first_page(&store, &[0xff; 64], 0o600);
    staged(&store.join("watermark.tmp"), marked);
    let live = fs::File::options()
        .write(true)
        .open(store.join("watermark"))
        .unwrap();
    let past = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    live.set_modified(past).unwrap();
    let stood = [names(&store), names(&state)];
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let ended = emptied(&mut lock, &[]);
    let script = SCRIPT.take().expect("the script this case set");
    let changing = |step: &RecordStep| {
        matches!(
            step,
            RecordStep::Write | RecordStep::FileSync | RecordStep::Unlink
        )
    };
    let changed: Vec<RecordStep> = (script.reached.into_iter())
        .map(|(step, _)| step)
        .filter(changing)
        .collect();
    let unwritten = live.metadata().unwrap().modified().unwrap() == past;
    let stands = [names(&store), names(&state)];
    let stage = fs::read(store.join("watermark.tmp")).unwrap();
    drop(lock);
    remove(&state);
    let ended = ended.unwrap_err();
    assert!(
        ended.contains("its first coverage page \"page-1-0\"")
            && ended.contains("so nothing is removed"),
        "{ended}"
    );
    assert_eq!(
        (changed, unwritten),
        (Vec::new(), true),
        "(the write, sync and unlink steps the look reached, the live log's file is unwritten)"
    );
    assert_eq!(stands, stood, "every entry stands");
    assert_eq!(stage, marked, "the stage holds its bytes");
}

/// The control: a complete empty first page of the owner's mode 0600 beside an unmarked watermark and no
/// shard record, the store a first run leaves when it stops between its first page and its shard record. The
/// next open takes that store, so no refusal rests on the page: a reset over it is no refused plan, a reset
/// stopped behind its first removal removed the page and left the local record, and the next open takes what
/// stands for a first run, as it took the store before the reset. The page a build of page format 1 left is
/// taken the same way: the create of the shard counts it as unwritten, and the look judges it as the create
/// does.
#[test]
fn a_reset_over_a_first_run_s_empty_page_and_no_shard_record_goes_on_and_the_open_takes_the_store()
{
    for (format, page) in [(2, empty_first_page()), (1, empty_first_page_of_format_1())] {
        let (state, mut lock) = shardless(&format!("reset-plan-control-open-{format}"));
        let store = state.join(STORE_DIR);
        plant_first_page(&store, &page, 0o600);
        let resumed = volume_session(&mut lock, "vol-0a").unwrap();
        assert_eq!(resumed.epoch().get(), 2, "the open takes the page");
        assert_eq!(names(&store), ["page-1-0", "shard-1", "watermark"]);
        drop(lock);
        remove(&state);

        let (state, mut lock) = shardless(&format!("reset-plan-control-{format}"));
        let store = state.join(STORE_DIR);
        plant_first_page(&store, &page, 0o600);
        fs::write(state.join("authority"), b"a local record").unwrap();
        let (ended, removal) = reset_stopped_behind_its_first_removal(&mut lock);
        let ended = ended.unwrap_err();
        assert!(
            removal && ended.contains("the entry \"authority\" is not removed"),
            "format {format}: {ended}"
        );
        assert_eq!(names(&store), ["watermark"], "the page went first");
        assert!(state.join("authority").exists(), "the local record stands");
        let first = volume_session(&mut lock, "vol-0a").unwrap();
        assert_eq!(first.epoch().get(), 2, "a first run, as before the reset");
        drop(lock);
        fs::remove_file(state.join("authority")).unwrap();
        remove(&state);
    }
}

/// The create of the shard opens a first coverage page that stands for reading and writing, and the reset's
/// look judges the page through that open. A page that reads and unlinks and takes no open for writing, as a
/// file under fs-verity does, is a complete empty page at its first version to a look that reads it alone,
/// and the session's create refuses it. Over a store with no shard record, an unmarked watermark and such a
/// page, beside a local record, the open refuses the store for the page, the reset refuses the plan with
/// nothing removed and the page's bytes as they stood, and the open still refuses. Once the page takes an
/// open for writing, the store is the control's and the open takes it.
fn a_page_that_takes_no_open_refuses_the_plan(errno: i32, act: &str) {
    let (state, mut lock) = shardless("reset-plan-unwritable");
    let store = state.join(STORE_DIR);
    fs::write(state.join("authority"), b"a local record").unwrap();
    plant_first_page(&store, &empty_first_page(), 0o600);
    let stood = [names(&store), names(&state)];
    let page = fs::read(store.join("page-1-0")).unwrap();
    UNWRITABLE.set(Some(errno));
    let before = volume_session(&mut lock, "vol-0a");
    let (ended, removal) = reset_stopped_behind_its_first_removal(&mut lock);
    let behind = volume_session(&mut lock, "vol-0a");
    UNWRITABLE.set(None);
    let before = before.unwrap_err();
    assert!(
        before.contains("soak store: Refused(Unsent)"),
        "before the reset: {before}"
    );
    let ended = ended.unwrap_err();
    assert!(
        ended.contains("its first coverage page \"page-1-0\"")
            && ended.contains("so nothing is removed"),
        "{ended}"
    );
    let removes = ended.contains("remove that page");
    assert!(
        ended.ends_with(act) && removes == (errno == libc::EPERM),
        "errno {errno}: a refused open names the page's removal where its own state can refuse it, and a \
         failed one names none: {ended}"
    );
    assert!(!removal, "the refused plan reached no removal");
    let behind = behind.map(|session| session.epoch().get()).unwrap_err();
    assert!(
        behind.contains("soak store: Refused(Unsent)"),
        "behind the reset: {behind}"
    );
    assert_eq!([names(&store), names(&state)], stood, "every entry stands");
    let stands = fs::read(store.join("page-1-0")).unwrap();
    assert!(stands == page, "the page keeps its bytes");
    let taken = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!(taken.epoch().get(), 2, "the open takes a page it can write");
    drop(lock);
    fs::remove_file(state.join("authority")).unwrap();
    remove(&state);
}

#[test]
fn a_reset_refuses_a_plan_over_a_first_page_that_takes_no_open_for_writing() {
    let denied = ": where the page's own mode or attributes refuse the open, remove that page, with no owner \
                  started over the store meanwhile; otherwise keep the page and end what refused the open; then \
                  run the reset again";
    a_page_that_takes_no_open_refuses_the_plan(libc::EPERM, denied);
    let unread = ": keep the page, end what refused the open, and run the reset again";
    a_page_that_takes_no_open_refuses_the_plan(libc::EIO, unread);
}

/// An unmarked format 3 watermark of sixty-four slots, the fewest a file holds, as the decision on the format
/// states its bytes: the 128-byte header, format 2's with version 3 and 64 zero bytes behind it, and free
/// slots of 128 bytes, each the marker, zeros to byte 116 and the leading 12 bytes of the SHA-256 of its index
/// and those 116 bytes.
fn unmarked_format_3() -> Vec<u8> {
    let mut file = b"WMRK".to_vec();
    file.extend(3u16.to_be_bytes());
    file.extend(64u32.to_be_bytes());
    file.resize(32, 0);
    let digest = Sha256::digest(&file);
    file.extend(digest);
    file.resize(128, 0);
    for index in 0u32..64 {
        let mut slot = [0; 128];
        slot[0] = 0xff;
        let digest = Sha256::new()
            .chain_update(index.to_be_bytes())
            .chain_update(&slot[..116])
            .finalize();
        slot[116..].copy_from_slice(&digest[..12]);
        file.extend(slot);
    }
    file
}

/// The image a stop between the link and the rename of a conversion leaves ahead of the first shard's create:
/// an unmarked format 3 watermark and, under its staging name, the whole format 2 file of its slot count that
/// the conversion staged. The next open sweeps the staged file and takes the store for a first run, so no
/// refusal rests on either entry. One reset over that image, beside a local record, reads the log with no
/// sweep: it reaches one unlink for each of the three entries, the staged file still stands at the first of
/// them, every unlink passes, and the next run is a first run.
#[test]
fn a_reset_over_a_whole_staged_watermark_beside_an_unmarked_format_3_log_unlinks_each_entry_once() {
    use std::cell::RefCell;
    use std::rc::Rc;

    let image = |name: &str| {
        let state = state(name);
        let lock = lock(&state);
        drop(store_dir(&lock).unwrap());
        let store = state.join(STORE_DIR);
        staged(&store.join("watermark"), &unmarked_format_3());
        let whole = Watermark::default().encode().unwrap();
        staged(&store.join("watermark.tmp"), &whole);
        (state, lock, store)
    };
    let (state, mut lock, store) = image("reset-staged-open");
    let first = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!(first.epoch().get(), 2, "the open takes the image");
    assert_eq!(names(&store), ["page-1-0", "shard-1", "watermark"]);
    drop(lock);
    remove(&state);

    let (state, mut lock, store) = image("reset-staged");
    fs::write(state.join("authority"), b"a local record").unwrap();
    // The store directory's entries as each unlink finds them.
    let found = Rc::new(RefCell::new(Vec::new()));
    let (seen, listed) = (Rc::clone(&found), store.clone());
    let observe = move |step| {
        if step == RecordStep::Unlink {
            seen.borrow_mut().push(names(&listed));
        }
    };
    let (ended, reached) = scripted_run(&[], observe, || emptied(&mut lock, &[]));
    // The reset looks names up, unlinks and syncs directories: it reaches no step of a record's write.
    let written = |step: &RecordStep| {
        use RecordStep::{Create, FileSync, Link, Rename, Write};
        matches!(step, Create | Write | FileSync | Link | Rename)
    };
    let wrote = reached.iter().any(|(step, _)| written(step));
    assert!(!wrote, "the reset's steps: {reached:?}");
    assert_eq!(
        ended,
        Ok(3),
        "the staged file, the local record and the log"
    );
    assert_eq!(
        *found.borrow(),
        [
            vec!["watermark", "watermark.tmp"],
            vec!["watermark"],
            vec!["watermark"]
        ],
        "the store directory at each unlink: the staged file's, the local record's and the log's"
    );
    assert_eq!(names(&store), [""; 0]);
    assert_eq!(names(&state), ["bind.lock", STORE_DIR]);
    let first = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!(first.epoch().get(), 2, "a first run behind the reset");
    drop(lock);
    remove(&state);
}

/// A staging entry of the watermark's that the sweep of the next open keeps, for which both opens refuse the
/// store ahead of their load of the log: one whose bytes decode as no watermark, as a write cut inside the
/// staged file leaves them, and a whole staged watermark under another spelling of the staging name. The
/// watermark beside it loads and holds no mark, so no refusal rests on the watermark's own file, and the
/// reset's order removes the staging entry first. The reset refuses the plan with nothing removed.
#[test]
fn a_reset_over_a_store_with_no_shard_record_refuses_a_plan_that_removes_a_staging_entry_the_open_refuses_for()
 {
    let cut = |state: &Path, store: &Path| {
        fs::write(state.join("authority"), b"a local record").unwrap();
        let staging = store.join("watermark.tmp");
        staged(&staging, b"a cut watermark");
        staging
    };
    plan_refused(
        "reset-plan-staged",
        cut,
        "the staging entry \"watermark.tmp\" of its watermark",
        ("kept the staging entry \"watermark.tmp\"", true),
    );
    let respelled = |state: &Path, store: &Path| {
        fs::write(state.join("authority"), b"a local record").unwrap();
        let staging = store.join("watermark.TMP");
        staged(&staging, &Watermark::default().encode().unwrap());
        staging
    };
    plan_refused(
        "reset-plan-respelled",
        respelled,
        "the staging entry \"watermark.TMP\" of its watermark",
        ("kept the staging entry \"watermark.TMP\"", true),
    );
}

#[test]
fn a_reset_over_a_store_with_no_shard_record_refuses_a_plan_that_removes_the_entry_a_conversion_of_the_watermark_refuses_over()
 {
    use crate::storage::store::OWNER_ERRNO;

    let displaced = "the displaced name \"watermark.displaced\" of its watermark";
    let out = "with no owner started over the store, and only where the watermark is the file the store's \
               owner last wrote and holds every mark that owner raised, rename that entry to an unused name \
               on the store's file system, outside the store directory and in a place this reset does not \
               empty, sync the store directory and the directory of the new name, and run the reset again; \
               where that is not shown, keep both files";
    let converted = include_bytes!("../storage/store/fixtures/watermark-v3.marks").to_vec();
    let own = converted.clone();
    let interrupted = move |state: &Path, store: &Path| {
        fs::write(state.join("authority"), b"a local record").unwrap();
        fs::remove_file(store.join("watermark")).unwrap();
        staged(&store.join("watermark"), &unmarked_format_3());
        let displaced = store.join("watermark.displaced");
        staged(&displaced, &own);
        displaced
    };
    let aside = state("reset-plan-displaced-aside");
    let saved = aside.join("watermark.displaced");
    // The line's step: a rename on the store's file system, and a sync of both directories.
    let renamed = |planted: &Path| {
        fs::rename(planted, &saved).unwrap();
        for directory in [planted.parent().unwrap(), &aside] {
            fs::File::open(directory).unwrap().sync_all().unwrap();
        }
    };
    plan_refused_then(
        "reset-plan-displaced",
        &interrupted,
        displaced,
        (
            "the displaced name \"watermark.displaced\" holds an entry",
            true,
        ),
        renamed,
    );
    assert_eq!(
        fs::read(&saved).ok().as_ref(),
        Some(&converted),
        "the entry renamed out of the store directory, behind the reset"
    );
    remove(&aside);
    let (state, mut lock) = shardless("reset-plan-displaced-step");
    interrupted(&state, &state.join(STORE_DIR));
    let (ended, _) = reset_stopped_behind_its_first_removal(&mut lock);
    drop(lock);
    remove(&state);
    let ended = ended.unwrap_err();
    assert!(ended.contains(displaced), "{ended}");
    assert_eq!(
        ended
            .split_once("so nothing is removed: ")
            .map(|(_, step)| step),
        Some(out),
        "the step behind the refusal: the condition, the entry's rename on the store's file system and \
         the sync of both directories"
    );
    let (state, mut lock) = shardless("reset-plan-displaced-unconverted");
    let store = state.join(STORE_DIR);
    fs::write(state.join("authority"), b"a local record").unwrap();
    staged(&store.join("watermark.displaced"), &converted);
    let stood = [names(&store), names(&state)];
    OWNER_ERRNO.set(Some(libc::ENOENT));
    let (ended, removal) = reset_stopped_behind_its_first_removal(&mut lock);
    assert_eq!(OWNER_ERRNO.take(), None, "the look's load ran the lookup");
    assert_eq!(
        ended.unwrap_err(),
        "soak store: the watermark's read failed and told no format version: No such file or directory (os \
         error 2); with no shard record the entry that the displaced name \"watermark.displaced\" of the \
         watermark resolves to may be for another build to judge, so nothing is removed: keep both files in \
         place, start no owner over the store, and run the reset again once the watermark reads",
        "the look's line where the load of the watermark failed at the lookup of the log's user"
    );
    assert!(!removal, "the refused plan reached no removal");
    assert_eq!([names(&store), names(&state)], stood, "every entry stands");
    let beside = emptied(&mut lock, &[]).unwrap_err();
    assert!(
        beside.contains(displaced) && beside.contains(out),
        "beside a watermark of the format this build writes: {beside}"
    );
    assert_eq!([names(&store), names(&state)], stood, "every entry stands");
    fs::remove_file(store.join("watermark.displaced")).unwrap();
    assert_eq!(
        emptied(&mut lock, &[]),
        Ok(2),
        "with the entry gone: the local record and the log"
    );
    assert_eq!(names(&store), [""; 0]);
    let first = volume_session(&mut lock, "vol-0a").unwrap();
    assert_eq!(first.epoch().get(), 2, "a first run behind the reset");
    drop(lock);
    remove(&state);
}

#[test]
fn a_reset_goes_on_over_a_copy_of_the_watermark_at_its_displaced_name_which_the_next_open_clears() {
    let (state, mut lock) = shardless("reset-plan-displaced-copy");
    let store = state.join(STORE_DIR);
    fs::write(state.join("authority"), b"a local record").unwrap();
    let committed = include_bytes!("../storage/store/fixtures/watermark-v2.marks");
    let mut other = Watermark::default();
    let another = Key::Shard(Shard::new(SHARD + 1).unwrap());
    assert!(other.adopt(&Watermark::decode(committed).unwrap(), &[another]));
    let own = other.encode().unwrap();
    assert_ne!(own, Watermark::default().encode().unwrap());
    fs::remove_file(store.join("watermark")).unwrap();
    staged(&store.join("watermark"), &own);
    staged(&store.join("watermark.displaced"), &own);
    let ended = emptied(&mut lock, &[]);
    let left = names(&store);
    let first = volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get());
    drop(lock);
    remove(&state);
    assert_eq!(
        (ended, left, first),
        (Ok(3), vec![], Ok(2)),
        "(the reset, which removes the copy, the local record and the log; the store directory behind it; a \
         first run's session epoch behind the reset)"
    );
}

/// A reset reads the watermark twice beside an entry at its displaced name: once for its plan, and again
/// where it holds that entry to the watermark's marks. A read that fails shows nothing of the watermark, so
/// the reset removes nothing and gives no step for the entry: it ends with the line of a watermark whose read
/// failed, with that read's own error, behind its look at the displaced name, and every entry stands, each of
/// the store directory with its bytes. The entry is a separate file of mode 0600 with one name that holds
/// the watermark's bytes, which a reset whose two reads pass removes with the watermark. A reset that went
/// by the second read alone would remove both files where the first read failed, and one that dropped the
/// second read's error would tell the operator to move the entry.
#[test]
fn a_reset_whose_read_of_the_watermark_fails_beside_a_copy_at_its_displaced_name_removes_and_advises_nothing()
 {
    use crate::storage::store::READ_ERRNO;

    let line = "soak store: the watermark's read failed and told no format version: Input/output error (os \
                error 5); with no shard record the entry that the displaced name \"watermark.displaced\" of \
                the watermark resolves to may be for another build to judge, so nothing is removed: keep \
                both files in place, start no owner over the store, and run the reset again once the \
                watermark reads";
    // The reset's looks in order: the shard record's name, the watermark's, the watermark's staging name and
    // its displaced name. The first read of the watermark stands ahead of the third look and the second read
    // behind the fourth, so `None` sets the fault ahead of the reset, for the first read, and `Some(4)` at
    // the look at the displaced name, for the second.
    let rows = [
        ("reset-plan-copy-first-read", None),
        ("reset-plan-copy-second-read", Some(4)),
    ];
    let ended = rows.map(|(case, at)| {
        let (state, mut lock) = shardless(case);
        let store = state.join(STORE_DIR);
        fs::write(state.join("authority"), b"a local record").unwrap();
        let own = fs::read(store.join("watermark")).unwrap();
        staged(&store.join("watermark.displaced"), &own);
        let stood = ([names(&store), names(&state)], contents(&store));
        let mut looks = 0;
        let fault = move |step: RecordStep| {
            looks += usize::from(step == RecordStep::Probe);
            if step == RecordStep::Probe && Some(looks) == at {
                READ_ERRNO.set(Some(libc::EIO));
            }
        };
        if at.is_none() {
            READ_ERRNO.set(Some(libc::EIO));
        }
        let (ended, reached) = scripted_run(&[], fault, || emptied(&mut lock, &[]));
        let untaken = READ_ERRNO.take();
        let count = |of: RecordStep| reached.iter().filter(|(step, _)| *step == of).count();
        let (looked, unlinks) = (count(RecordStep::Probe), count(RecordStep::Unlink));
        let stands = ([names(&store), names(&state)], contents(&store)) == stood;
        drop(lock);
        remove(&state);
        (ended, unlinks, stands, (untaken, looked))
    });
    let refused = (Err(line.to_owned()), 0, true, (None, 4));
    assert_eq!(
        ended,
        [refused.clone(), refused],
        "(the fault at the reset's first read of the watermark, at its second): the reset's line; the \
         unlinks it reached; whether every entry stands, each of the store directory with its bytes; the \
         fault a read left untaken, and the reset's looks, the last of them at the displaced name"
    );
}

/// When `watermark` is absent, the reset refuses the plan before removing any entry if `watermark.displaced`
/// contains a mark. If `watermark.displaced` encodes `Watermark::default()`, the reset removes it along with
/// the local record.
#[test]
fn a_reset_over_a_store_with_no_watermark_keeps_a_marked_log_at_the_displaced_name_and_removes_an_unmarked_one()
 {
    let (state, mut lock) = shardless("reset-plan-displaced-alone");
    let store = state.join(STORE_DIR);
    fs::write(state.join("authority"), b"a local record").unwrap();
    let marked = include_bytes!("../storage/store/fixtures/watermark-v2.marks");
    assert_ne!(Watermark::decode(marked), Ok(Watermark::default()));
    fs::remove_file(store.join("watermark")).unwrap();
    let displaced = store.join("watermark.displaced");
    staged(&displaced, marked);
    let stood = [names(&store), names(&state)];
    let (ended, removal) = reset_stopped_behind_its_first_removal(&mut lock);
    let line = ended.unwrap_err();
    assert!(
        line.contains("the displaced name \"watermark.displaced\" of its watermark")
            && line.contains(
                "rename that entry to an unused name on the store's file system, outside the store \
                 directory and in a place this reset does not empty, sync the store directory and the \
                 directory of the new name,"
            ),
        "{line}"
    );
    assert!(!removal, "the refused plan reached no removal");
    assert_eq!([names(&store), names(&state)], stood, "every entry stands");
    assert_eq!(
        fs::read(&displaced).ok().as_deref(),
        Some(&marked[..]),
        "the marked log holds its bytes"
    );
    fs::remove_file(&displaced).unwrap();
    staged(&displaced, &Watermark::default().encode().unwrap());
    assert_eq!(
        emptied(&mut lock, &[]),
        Ok(2),
        "over a log with no mark at the displaced name: that log and the local record"
    );
    assert_eq!(names(&store), [""; 0]);
    drop(lock);
    remove(&state);
}

/// A retained staging entry prevents the create from linking its staging name. The reset refuses a plan that removes
/// such an entry.
#[test]
fn a_reset_refuses_a_plan_that_removes_a_kept_staging_entry_of_a_record_the_first_run_creates() {
    let rows = [
        ("reset-plan-shard-stage", "shard-1.tmp", 0o600),
        ("reset-plan-page-stage", "page-1-0.tmp", 0o600),
        ("reset-plan-closed-stage", "shard-1.tmp", 0o000),
    ];
    for (name, record, mode) in rows {
        let cut = |state: &Path, store: &Path| {
            fs::write(state.join("authority"), b"a local record").unwrap();
            let staging = store.join(record);
            staged(&staging, b"a cut record");
            fs::set_permissions(&staging, fs::Permissions::from_mode(mode)).unwrap();
            staging
        };
        let entry = format!("the staging entry {record:?} of a record its first run creates");
        plan_refused(name, cut, &entry, ("soak store: Unknown", false));
    }
    let linked = |state: &Path, store: &Path| {
        fs::write(state.join("authority"), b"a local record").unwrap();
        let staging = store.join("shard-1.tmp");
        staged(&staging, b"");
        fs::hard_link(&staging, store.join("second")).unwrap();
        staging
    };
    let entry = "the staging entry \"shard-1.tmp\" of a record its first run creates";
    let unknown = ("soak store: Unknown", false);
    plan_refused("reset-plan-linked-stage", linked, entry, unknown);
    let (state, mut lock) = shardless("reset-plan-empty-stage");
    let store = state.join(STORE_DIR);
    fs::write(state.join("authority"), b"a local record").unwrap();
    staged(&store.join("shard-1.tmp"), b"");
    staged(&store.join("page-1-0.tmp"), &empty_first_page());
    let ended = emptied(&mut lock, &[]);
    assert_eq!(
        ended,
        Ok(4),
        "the reset goes on over entries the sweep removes"
    );
    assert_eq!(names(&store), [""; 0]);
    drop(lock);
    remove(&state);
    let beside_a_page = |state: &Path, store: &Path| {
        fs::write(state.join("authority"), b"a local record").unwrap();
        plant_first_page(store, &empty_first_page(), 0o600);
        let staging = store.join("page-1-0.tmp");
        staged(&staging, b"a cut record");
        staging
    };
    let entry = "the staging entry \"page-1-0.tmp\" of a record its first run creates";
    let unavailable = ("soak store: Unavailable", false);
    plan_refused("reset-plan-page-stands", beside_a_page, entry, unavailable);
}

/// A lookup of the user the log runs as that fails inside the reset's look states nothing of the watermark's
/// file, so it keeps no plan. Over a store with no shard record, an unmarked watermark and a first coverage
/// page the create of the shard refuses, beside a local record, the reset whose look meets the failed lookup
/// refuses the plan for the page, as it does where the lookup passes: it reaches no removal, every entry
/// stands, and the next open refuses the store for the page as before.
#[test]
fn a_failed_lookup_of_the_log_s_user_in_a_reset_s_look_is_no_guard_of_the_plan() {
    use crate::storage::store::{OWNER_ERRNO, READ_ERRNO};

    for (case, fault, errno) in [
        ("reset-plan-lookup", &OWNER_ERRNO, libc::ENOENT),
        ("reset-plan-read", &READ_ERRNO, libc::EIO),
    ] {
        let (state, mut lock) = shardless(case);
        let store = state.join(STORE_DIR);
        fs::write(state.join("authority"), b"a local record").unwrap();
        plant_first_page(&store, &[0xff; 64], 0o600);
        let stood = [names(&store), names(&state)];
        fault.set(Some(errno));
        let (ended, removal) = reset_stopped_behind_its_first_removal(&mut lock);
        assert_eq!(fault.take(), None, "{case}: the look's load took the fault");
        let ended = ended.unwrap_err();
        assert!(
            ended.contains("its first coverage page \"page-1-0\"")
                && ended.contains("so nothing is removed"),
            "{case}: {ended}"
        );
        assert!(!removal, "{case}: the refused plan reached no removal");
        assert_eq!(
            [names(&store), names(&state)],
            stood,
            "{case}: every entry stands"
        );
        let refused = volume_session(&mut lock, "vol-0a").unwrap_err();
        assert!(
            refused.contains("soak store: Refused(Unsent)"),
            "{case}: {refused}"
        );
        drop(lock);
        remove(&state);
    }
}

/// With a version-4 watermark, the reset refuses the plan for `page-1-0` before the first removal.
#[test]
fn a_watermark_of_an_unread_version_is_no_guard_of_a_reset_s_plan() {
    type Planted = fn(&[u8]) -> Vec<u8>;
    let rows: [(&str, Planted, bool); 2] = [
        ("reset-plan-unread", |own| under_version(own, 4), false),
        (
            "reset-plan-torn",
            |own| {
                let mut torn = own.to_vec();
                torn[70] ^= 1;
                torn
            },
            true,
        ),
    ];
    for (case, planted, guards) in rows {
        let (state, mut lock) = shardless(case);
        let store = state.join(STORE_DIR);
        fs::write(state.join("authority"), b"a local record").unwrap();
        let watermark = store.join("watermark");
        let planted = planted(&fs::read(&watermark).unwrap());
        fs::write(&watermark, &planted).unwrap();
        plant_first_page(&store, &[0xff; 64], 0o600);
        let (ended, removal) = reset_stopped_behind_its_first_removal(&mut lock);
        let refused_for_the_page = ended.is_err_and(|line| {
            line.contains("its first coverage page \"page-1-0\"")
                && line.contains("so nothing is removed")
        });
        let stands = fs::read(&watermark).is_ok_and(|bytes| bytes == planted);
        drop(lock);
        remove(&state);
        assert_eq!(
            (refused_for_the_page, removal, stands),
            (!guards, guards, true),
            "{case}: (the look refuses the plan for the page, the reset reached a removal, the watermark holds \
             its bytes)"
        );
    }
}

fn marked_watermark(name: &str) -> Vec<u8> {
    let first = state(name);
    let mut session = lock(&first);
    volume_session(&mut session, "vol-0a").unwrap();
    let marked = fs::read(first.join("soak-store/watermark")).unwrap();
    drop(session);
    remove(&first);
    assert_ne!(
        marked,
        Watermark::default().encode().unwrap(),
        "the session's watermark holds a mark"
    );
    marked
}

#[test]
fn a_reset_s_look_behind_a_watermark_of_an_unread_version_refuses_a_plan_over_a_stage_that_holds_bytes()
 {
    const EXACT: &str = "watermark.tmp";
    let unmarked = Watermark::default().encode().unwrap();
    let marked = marked_watermark("reset-unread-marked");
    let own = under_version(&unmarked, 4);
    let writer = |name: &str| {
        format!(
            "soak store: watermark: format version 4, this build reads versions 2 and 3; with no shard record \
             the staging entry {name:?} of the watermark is for a build that reads that version to judge; a \
             reset that stopped behind its removal would leave a store the next open takes for a first run \
             beside the volume's local records, so nothing is removed: keep both files in place, start no owner \
             over the store, and run the reset of a lab build that reads that version"
        )
    };
    let removes = |name: &str| {
        format!(
            "soak store: with no shard record the next open refuses this store for the staging entry {name:?} of \
             its watermark, which the sweep of that open keeps; a reset that stopped behind its removal would \
             leave a store the next open takes for a first run beside the volume's local records, so nothing is \
             removed: remove that entry, with no owner started over the store meanwhile, and run the reset again"
        )
    };
    type Row<'a> = (&'a str, u16, u32, bool, &'a str, &'a [u8], Option<bool>);
    let rows: [Row<'_>; 10] = [
        (
            "reset-unread-stage",
            4,
            0o600,
            false,
            EXACT,
            &unmarked,
            Some(true),
        ),
        (
            "reset-unread-marked-stage",
            4,
            0o600,
            false,
            EXACT,
            &marked,
            Some(true),
        ),
        (
            "reset-unread-own-stage",
            4,
            0o600,
            false,
            EXACT,
            &own,
            Some(true),
        ),
        (
            "reset-unread-respelled-stage",
            4,
            0o600,
            false,
            "WATERMARK.tmp",
            b"",
            Some(true),
        ),
        (
            "reset-unread-shared-stage",
            4,
            0o644,
            false,
            EXACT,
            &unmarked,
            Some(true),
        ),
        (
            "reset-unread-linked-stage",
            4,
            0o600,
            true,
            EXACT,
            &unmarked,
            Some(true),
        ),
        (
            "reset-unread-empty-stage",
            4,
            0o600,
            false,
            EXACT,
            b"",
            None,
        ),
        ("reset-read-stage", 3, 0o600, false, EXACT, &unmarked, None),
        (
            "reset-read-own-stage",
            3,
            0o600,
            false,
            EXACT,
            &own,
            Some(false),
        ),
        (
            "reset-read-respelled-stage",
            3,
            0o600,
            false,
            "WATERMARK.tmp",
            b"",
            Some(false),
        ),
    ];
    for (case, version, mode, linked, name, stage, unread) in rows {
        let (state, mut lock) = shardless(case);
        let store = state.join(STORE_DIR);
        fs::write(state.join("authority"), b"a local record").unwrap();
        let watermark = store.join("watermark");
        let planted = under_version(&fs::read(&watermark).unwrap(), version);
        fs::write(&watermark, &planted).unwrap();
        fs::set_permissions(&watermark, fs::Permissions::from_mode(mode)).unwrap();
        if linked {
            fs::hard_link(&watermark, state.join("second-name")).unwrap();
        }
        staged(&store.join(name), stage);
        let stood = [contents(&store), contents(&state)];
        let (ended, removal) = reset_stopped_behind_its_first_removal(&mut lock);
        let stands = [contents(&store), contents(&state)] == stood;
        drop(lock);
        remove(&state);
        let refusal = unread.map(|unread| match unread {
            true => writer(name),
            false => removes(name),
        });
        assert_eq!(
            (ended.err().filter(|_| !removal), removal, stands),
            (refusal, unread.is_none(), unread.is_some()),
            "{case}: (the line of a plan refused ahead of every removal, the reset reached a removal, every \
             entry holds its bytes)"
        );
    }
}

/// With a version-4 watermark, the reset refuses the plan for an entry at the watermark's displaced name before
/// the first removal. The error lists the versions this build reads (2 and 3) and directs the operator to run
/// the reset with a lab build that reads version 4.
#[test]
fn a_reset_s_look_behind_a_watermark_of_an_unread_version_leaves_an_entry_at_the_displaced_name_to_a_build_that_reads_it()
 {
    for (case, linked) in [
        ("reset-unread-displaced", false),
        ("reset-unread-linked-displaced", true),
    ] {
        let (state, mut lock) = shardless(case);
        let store = state.join(STORE_DIR);
        fs::write(state.join("authority"), b"a local record").unwrap();
        let watermark = store.join("watermark");
        let planted = under_version(&fs::read(&watermark).unwrap(), 4);
        fs::write(&watermark, &planted).unwrap();
        if linked {
            fs::hard_link(&watermark, state.join("second-name")).unwrap();
        }
        let displaced = store.join("watermark.displaced");
        staged(&displaced, &Watermark::default().encode().unwrap());
        let inodes = || {
            [&watermark, &displaced].map(|path| fs::metadata(path).ok().map(|entry| entry.ino()))
        };
        let stood = (inodes(), [contents(&store), contents(&state)]);
        let (ended, removal) = reset_stopped_behind_its_first_removal(&mut lock);
        let told = ended.is_err_and(|line| {
            line == "soak store: watermark: format version 4, this build reads versions 2 and 3; with no \
                     shard record the entry that the displaced name \"watermark.displaced\" of the watermark \
                     resolves to is for a build that reads that version to judge; a reset that stopped \
                     behind its removal would leave a store the next open takes for a first run beside the \
                     volume's local records, so nothing is removed: keep both files in place, start no owner \
                     over the store, and run the reset of a lab build that reads that version"
        });
        let stands = (inodes(), [contents(&store), contents(&state)]) == stood;
        drop(lock);
        remove(&state);
        assert_eq!(
            (told, removal, stands),
            (true, false, true),
            "{case}: (the look refuses the plan for the entry with the step of a build that reads the version, \
             the reset reached a removal, the watermark and the entry hold their inodes and every entry its \
             bytes)"
        );
    }
}

/// For the watermark's staging entry the reset's look restates the rule by which the sweep of an open keeps
/// or removes it (`staging_kept` of `unguarded`), and this case holds the two to each other on ten images
/// of the store directory. On nine, the look over the store's own listing, with the load it makes of the log
/// beside the entry, refuses the plan for the entry exactly where the opener's constructor, which sweeps,
/// refuses. The sweep removes an empty file, a whole watermark of no mark, and a whole watermark with
/// marks beside a log that loads and whose file then syncs; it keeps a watermark with marks beside no log
/// and beside a log that stands and does not load, a file of two names, and bytes that decode as no
/// watermark, beside a log and beside none. The log that does not load fails the lookup of its user, in the
/// look's load and in the sweep's. The tenth image is the one difference in which the look passes a plan:
/// a watermark with marks beside a log that loads and whose sync fails in the sweep. The sweep keeps the
/// entry and the opener refuses; the look, which syncs nothing, passes the plan, since a failed sync is
/// reported once and is no state of an entry. On every image the look reaches no step of a write, a sync or
/// an unlink. No image holds a shard record, a marked log or a first coverage page, so the look refuses for
/// nothing but the entry.
#[test]
fn the_reset_s_look_judges_a_staging_entry_of_the_watermark_as_the_sweep_of_an_open_does() {
    use crate::storage::store::OWNER_ERRNO;

    let marked = marked_watermark("look-marked");
    let unmarked = Watermark::default().encode().unwrap();
    let cut = &b"a cut watermark"[..];
    // Each image: the staged bytes, the log's bytes where a log stands, whether the staged file has a second
    // name, the fault the image holds (a failed lookup of the log's user, or a failed sync of the log's file
    // in the sweep), and whether the sweep keeps the entry.
    let (log, cut_stage, unmarked_stage, marked_stage) =
        (Some(&unmarked), cut, &unmarked[..], &marked[..]);
    for (what, stage, log, linked, fault, kept) in [
        ("empty", &b""[..], log, false, "", false),
        ("no mark", unmarked_stage, log, false, "", false),
        ("no mark, no log", unmarked_stage, None, false, "", false),
        ("marks, a log", marked_stage, log, false, "", false),
        ("marks, no log", marked_stage, None, false, "", true),
        (
            "marks, a log not loaded",
            marked_stage,
            log,
            false,
            "lookup",
            true,
        ),
        (
            "marks, a log not synced",
            marked_stage,
            log,
            false,
            "sync",
            true,
        ),
        ("two names", unmarked_stage, log, true, "", true),
        ("cut", cut_stage, log, false, "", true),
        ("cut, no log", cut_stage, None, false, "", true),
    ] {
        let state = state("look-staging");
        let lock = lock(&state);
        let (dir, owner) = store_dir(&lock).unwrap();
        let directory = state.join(STORE_DIR);
        if let Some(log) = log {
            staged(&directory.join("watermark"), log);
        }
        staged(&directory.join("watermark.tmp"), stage);
        if linked {
            fs::hard_link(directory.join("watermark.tmp"), state.join("second")).unwrap();
        }
        let store = LocalStore::over(dir.clone(), owner).unwrap();
        // The store directory as the reset lists it: each name with its device and inode, and what the
        // watermark's name resolves to.
        let file = |name: &std::ffi::OsStr| {
            let entry = fs::symlink_metadata(dir.at(name)).ok()?;
            Some((entry.dev(), entry.ino()))
        };
        let names = dir.names().unwrap();
        let listed: Vec<_> = names.iter().map(|name| file(name).unwrap()).collect();
        // The lookup's failure, where the image has one, and whether the call it is set ahead of ran it.
        let fail = || OWNER_ERRNO.set((fault == "lookup").then_some(libc::ENOENT));
        fail();
        let look = || {
            unguarded(
                &store,
                file("watermark".as_ref()),
                (&names[..], &listed[..]),
                &[],
            )
        };
        let (looked, steps) = scripted_run(&[], |_| (), look);
        assert_eq!(OWNER_ERRNO.take(), None, "{what}: the look's load");
        drop(store);
        let read_only = steps.iter().all(|(step, _)| *step == RecordStep::Probe);
        assert!(read_only, "{what}: the look's steps: {steps:?}");
        let for_entry = match fault {
            "lookup" => {
                "the watermark's read failed and told no format version: No such file or directory (os error \
                 2); with no shard record the staging entry \"watermark.tmp\" of the watermark"
            }
            _ => "the staging entry \"watermark.tmp\" of its watermark",
        };
        let looked = looked.map_err(|refusal| refusal.contains(for_entry));
        let expected = if kept && fault != "sync" {
            Err(true)
        } else {
            Ok(())
        };
        assert_eq!(looked, expected, "{what}: the look");
        fail();
        // The sweep's sync of the log fails where the image says so; the run holds that the sync was reached.
        let unsynced = [(RecordStep::FileSync, Scripted::Errno(libc::EIO))];
        let outcomes = if fault == "sync" { &unsynced[..] } else { &[] };
        let (refused, _) = scripted_run(outcomes, |_| (), || HeldLog::in_dir(&dir).is_err());
        assert_eq!(OWNER_ERRNO.take(), None, "{what}: the sweep's load");
        assert_eq!(refused, kept, "{what}: the opener's sweep");
        assert_eq!(directory.join("watermark.tmp").exists(), kept, "{what}");
        drop(lock);
        remove(&state);
    }
}

/// A format 3 slot's digest binds its 116 body bytes to its index, so each exchanged body is sealed at its new
/// index and the file still decodes.
pub(in crate::soak) fn first_marks_exchanged(file: &[u8]) -> Vec<u8> {
    let mut out = file.to_vec();
    for (index, from) in [(0u32, 1), (1, 0)] {
        let body = &file[128 * (1 + from)..][..116];
        let digest = Sha256::new()
            .chain_update(index.to_be_bytes())
            .chain_update(body)
            .finalize();
        let slot = &mut out[128 * (1 + index as usize)..][..128];
        slot[..116].copy_from_slice(body);
        slot[116..].copy_from_slice(&digest[..12]);
    }
    out
}

#[test]
fn the_reset_s_look_refuses_a_plan_over_a_marked_stage_whose_layout_the_sweep_keeps_beside_a_log_that_loads()
 {
    let state = state("look-staging-layout");
    let lock = lock(&state);
    let (dir, owner) = store_dir(&lock).unwrap();
    let directory = state.join(STORE_DIR);
    staged(
        &directory.join("watermark"),
        &Watermark::default().encode().unwrap(),
    );
    let committed = include_bytes!("../storage/store/fixtures/watermark-v3.marks");
    let stage = first_marks_exchanged(committed);
    assert_eq!(
        (Watermark::decode(&stage), stage.len()),
        (Watermark::decode(committed), committed.len()),
        "control: the stage decodes to the committed file's marks"
    );
    staged(&directory.join("watermark.tmp"), &stage);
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
        )
    };
    let (looked, steps) = scripted_run(&[], |_| (), look);
    drop(store);
    let read_only = steps.iter().all(|(step, _)| *step == RecordStep::Probe);
    let for_entry = "the staging entry \"watermark.tmp\" of its watermark";
    let looked = looked.map_err(|refusal| refusal.contains(for_entry));
    let (refused, _) = scripted_run(&[], |_| (), || HeldLog::in_dir(&dir).is_err());
    let stands = fs::read(directory.join("watermark.tmp")).unwrap() == stage;
    drop(lock);
    remove(&state);
    assert!(read_only, "the look's steps: {steps:?}");
    assert_eq!(
        (looked, refused, stands),
        (Err(true), true, true),
        "(the look, the opener's sweep refuses, the stage holds its bytes)"
    );
}

/// The watermark's writer stages under one exact name, which the directory resolves. A directory that
/// equates names by a rule the look's scan does not read, as one that folds case beyond ASCII does, can
/// resolve that name to an entry it lists under another spelling, which the scan takes for no staging entry
/// of the log's. The reset looks the exact staging name up, through the step by which it looks up the store's
/// two names, and refuses the plan where the name resolves to an entry the listing does not hold under it,
/// and where the look fails otherwise than by finding nothing. This case has no such directory. It lists an
/// entry under a spelling with the Kelvin sign and, as the look is reached, links the exact staging name to
/// that entry's file, so the name resolves to a listed file that the listing holds under the other spelling
/// alone. The reset reaches no removal and every entry stands. Where the staging name links nothing the entry
/// under the other spelling guards nothing, and the reset completes. The watermark is an unmarked one of
/// format 3, whose next open converts it through the staging name. No open is run: on this directory the
/// open finds no entry under the staging name, so the case holds the look and not the open's refusal. A
/// second image holds the look to the name and the file together: the entry listed under the exact staging
/// name is exchanged, as the look is reached, for a file the listing holds under another name.
#[test]
fn a_reset_refuses_a_plan_where_the_watermark_s_staging_name_resolves_to_no_entry_listed_under_it()
{
    let state = state("reset-plan-alias");
    let mut lock = lock(&state);
    drop(store_dir(&lock).unwrap());
    let store = state.join(STORE_DIR);
    staged(&store.join("watermark"), &unmarked_format_3());
    fs::write(state.join("authority"), b"a local record").unwrap();
    let alias = "watermar\u{212a}.tmp";
    staged(&store.join(alias), b"a cut watermark");
    let stood = [names(&store), names(&state)];
    // The look at the staging name is the reset's third: the two ahead of it read the store's two names.
    let (listed, exact) = (store.join(alias), store.join("watermark.tmp"));
    let mut looks = 0;
    let observe = move |step| {
        looks += usize::from(step == RecordStep::Probe);
        if step == RecordStep::Probe && looks == 3 {
            fs::hard_link(&listed, &exact).unwrap();
        }
    };
    let (ended, reached) = scripted_run(&[], observe, || emptied(&mut lock, &[]));
    let ended = ended.unwrap_err();
    assert!(
        ended.contains("the staging name \"watermark.tmp\" of the watermark resolves to an entry that the store directory lists under no such name")
            && ended.contains("so nothing is removed"),
        "{ended}"
    );
    let removal = |reached: &[(RecordStep, Option<Scripted>)]| {
        reached.iter().any(|(step, _)| *step == RecordStep::Unlink)
    };
    assert!(!removal(&reached), "the refused plan reached no removal");
    fs::remove_file(store.join("watermark.tmp")).unwrap();
    assert_eq!([names(&store), names(&state)], stood, "every entry stands");
    let (probe, unread) = (RecordStep::Probe, Scripted::Errno(libc::EIO));
    let unread = [
        (probe, Scripted::Pass),
        (probe, Scripted::Pass),
        (probe, unread),
    ];
    let (ended, reached) = scripted_run(&unread, |_| {}, || emptied(&mut lock, &[]));
    let ended = ended.unwrap_err();
    assert!(
        ended.starts_with("soak store: the staging name \"watermark.tmp\" of the watermark cannot be looked up in the store directory, and nothing is removed"),
        "{ended}"
    );
    assert!(!removal(&reached), "the failed look reached no removal");
    assert_eq!([names(&store), names(&state)], stood, "every entry stands");
    assert_eq!(emptied(&mut lock, &[]), Ok(3), "the reset completes");
    assert_eq!(names(&store), [""; 0]);
    // The look tells the entry the staging name resolves to by its name and its file together. The listing
    // here holds the exact staging name over an empty file, which the sweep of an open removes, and a cut
    // staged watermark under a name that is no staging name. As the look is reached that entry is renamed
    // over the staging name, so the name resolves to a file that the listing holds under another name
    // alone and that the sweep of the next open keeps. The reset refuses the plan, where a look that told
    // the entry by its name alone or by its file alone would pass it. With no rename the staging name
    // resolves to the file listed under it, and the reset completes.
    let image = || {
        staged(&store.join("watermark"), &unmarked_format_3());
        fs::write(state.join("authority"), b"a local record").unwrap();
        staged(&store.join("watermark.tmp"), b"");
        staged(&store.join("spare"), b"a cut watermark");
    };
    image();
    let (other, exact) = (store.join("spare"), store.join("watermark.tmp"));
    let mut looks = 0;
    let observe = move |step| {
        looks += usize::from(step == RecordStep::Probe);
        if step == RecordStep::Probe && looks == 3 {
            fs::rename(&other, &exact).unwrap();
        }
    };
    let (ended, reached) = scripted_run(&[], observe, || emptied(&mut lock, &[]));
    let ended = ended.unwrap_err();
    assert!(
        ended.contains("the staging name \"watermark.tmp\" of the watermark resolves to an entry that the store directory lists under no such name")
            && ended.contains("so nothing is removed"),
        "{ended}"
    );
    assert!(!removal(&reached), "the refused plan reached no removal");
    assert_eq!(names(&store), ["watermark", "watermark.tmp"]);
    let renamed = fs::read(store.join("watermark.tmp")).unwrap();
    assert_eq!(
        renamed, b"a cut watermark",
        "the entry the name resolves to"
    );
    assert!(state.join("authority").exists(), "the local record stands");
    for name in ["watermark", "watermark.tmp"] {
        fs::remove_file(store.join(name)).unwrap();
    }
    fs::remove_file(state.join("authority")).unwrap();
    image();
    assert_eq!(emptied(&mut lock, &[]), Ok(4), "the reset completes");
    assert_eq!(names(&store), [""; 0]);
    drop(lock);
    remove(&state);
}

#[test]
fn a_reset_s_look_resolves_the_staging_name_behind_a_second_link_of_a_watermark_of_an_unread_version()
 {
    let (state, mut lock) = shardless("reset-unread-linked-alias");
    let store = state.join(STORE_DIR);
    fs::write(state.join("authority"), b"a local record").unwrap();
    let watermark = store.join("watermark");
    let planted = under_version(&fs::read(&watermark).unwrap(), 4);
    fs::write(&watermark, &planted).unwrap();
    fs::hard_link(&watermark, state.join("second-name")).unwrap();
    let alias = "watermar\u{212a}.tmp";
    staged(&store.join(alias), b"a cut watermark");
    let stood = [contents(&store), contents(&state)];
    let (listed, exact) = (store.join(alias), store.join("watermark.tmp"));
    let mut looks = 0;
    let observe = move |step| {
        looks += usize::from(step == RecordStep::Probe);
        if step == RecordStep::Probe && looks == 3 {
            fs::hard_link(&listed, &exact).unwrap();
        }
    };
    let (ended, reached) = scripted_run(&[], observe, || emptied(&mut lock, &[]));
    let removals = (reached.iter())
        .filter(|(step, _)| *step == RecordStep::Unlink)
        .count();
    fs::remove_file(store.join("watermark.tmp")).unwrap();
    let stands = [contents(&store), contents(&state)] == stood;
    drop(lock);
    remove(&state);
    let line = "soak store: watermark: format version 4, this build reads versions 2 and 3; with no shard \
                record the staging entry \"watermark.tmp\" of the watermark is for a build that reads that \
                version to judge; a reset that stopped behind its removal would leave a store the next open \
                takes for a first run beside the volume's local records, so nothing is removed: keep both \
                files in place, start no owner over the store, and run the reset of a lab build that reads \
                that version";
    assert_eq!(
        (ended, removals, stands),
        (Err(line.to_owned()), 0, true),
        "(the reset's end, the removals it reached with the staging name linked at the reset's third look, \
         every entry of the store and the state directory holds its bytes)"
    );
}

/// A record of the store is staged under one exact name, which the directory resolves, and the store's sweep
/// removes an entry under that exact name alone: an entry under another spelling of a staging name stands
/// behind it, whatever the entry holds. On a directory that folds case the exact staging name of a record a
/// first run creates can resolve to an entry that the listing holds under another spelling. The reset's look
/// counts the entry the name resolves to as kept unless the listing holds the opened file's device and inode
/// under exactly the staging name. This case has no such directory. It hands the look the listing that one
/// gives, with a row for each name the look reads: an empty file stands under the exact staging name, the
/// shard record's and the first coverage page's with no page standing, and the listing holds that file under
/// the spelling whose suffix is in capitals. The look refuses the plan for the entry, reaches no step but a
/// look, and every entry stands with its bytes. Handed the image's own listing, which holds the file under
/// the exact name, the look passes the plan. Each expected look is the sweep's over the same file: renamed
/// to the listed spelling the entry is one the store's sweep keeps for its spelling, and under the exact
/// name the sweep removes it. No open is run: on this directory a create finds no entry under its staging
/// name where the entry stands under the other spelling, so the case holds the look to the listing and to
/// the sweep, and not the open's refusal.
#[test]
fn the_reset_s_look_refuses_a_plan_where_a_first_run_record_s_staging_name_resolves_to_no_entry_listed_under_it()
 {
    let unmarked = Watermark::default().encode().unwrap();
    let rows = [
        ("shard-1.tmp", "shard-1.TMP"),
        ("page-1-0.tmp", "page-1-0.TMP"),
    ];
    // For each row, whether the look refuses the plan for the row's entry: over the listing that holds the
    // file under the other spelling, and over the image's own.
    let mut looks = Vec::new();
    for (staging, respelled) in rows {
        let state = state("look-respelled-stage");
        let lock = lock(&state);
        let (dir, owner) = store_dir(&lock).unwrap();
        let directory = state.join(STORE_DIR);
        staged(&directory.join("watermark"), &unmarked);
        staged(&directory.join(staging), b"");
        let held = contents(&directory);
        let store = LocalStore::over(dir.clone(), owner).unwrap();
        let file = |name: &std::ffi::OsStr| {
            let entry = fs::symlink_metadata(dir.at(name)).ok()?;
            Some((entry.dev(), entry.ino()))
        };
        let names = dir.names().unwrap();
        let listed: Vec<_> = names.iter().map(|name| file(name).unwrap()).collect();
        let respell = |name: &std::ffi::OsString| match *name == *staging {
            true => respelled.into(),
            false => name.clone(),
        };
        let folded: Vec<std::ffi::OsString> = names.iter().map(respell).collect();
        let entry = format!("the staging entry {staging:?} of a record its first run creates");
        let look = |names: &[std::ffi::OsString]| {
            let look = || {
                unguarded(
                    &store,
                    file("watermark".as_ref()),
                    (names, &listed[..]),
                    &[],
                )
            };
            let (looked, steps) = scripted_run(&[], |_| (), look);
            let read_only = steps.iter().all(|(step, _)| *step == RecordStep::Probe);
            assert!(read_only, "{staging}: the look's steps: {steps:?}");
            looked.map_err(|refusal| {
                refusal.contains(&entry) && refusal.contains("so nothing is removed")
            })
        };
        looks.push((staging, look(&folded), look(&names)));
        assert!(
            contents(&directory) == held,
            "{staging}: every entry stands with its bytes"
        );
        // The sweep of the store's records over the same file, under the listed spelling and under the
        // exact name.
        let swept = || -> Vec<String> {
            let (_, kept) = KeptStaging::parted(store.swept());
            kept.iter().map(ToString::to_string).collect()
        };
        fs::rename(directory.join(staging), directory.join(respelled)).unwrap();
        let spelling = "another spelling of a record's staging name";
        assert_eq!(
            swept(),
            [format!("kept the staging entry {respelled:?}: {spelling}")]
        );
        fs::rename(directory.join(respelled), directory.join(staging)).unwrap();
        assert_eq!(swept(), [""; 0], "{staging}: the sweep over the exact name");
        assert!(!directory.join(staging).exists(), "{staging}: removed");
        drop(store);
        drop(lock);
        remove(&state);
    }
    let expected = rows.map(|(staging, _)| (staging, Err(true), Ok(())));
    assert_eq!(
        looks, expected,
        "(the staging name, the look over the other spelling, the look over the exact name)"
    );
}

/// The reset looks the store's two names up ahead of its first removal, and a look that does not tell the
/// entry ends it with every entry as it stood: a look at the shard record's name or at the watermark's that
/// fails otherwise than by finding nothing, and a name that resolves to an entry the listing did not hold,
/// as one made behind the listing is. Each error names the name, and a further reset completes.
#[test]
fn a_reset_refuses_with_nothing_removed_where_a_record_s_name_is_not_looked_up_or_resolves_to_no_listed_entry()
 {
    let state = state("reset-looks");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let store = state.join(STORE_DIR);
    fs::write(state.join("authority"), b"record").unwrap();
    let stood = ["page-1-0", "shard-1", "watermark"];
    let records = || stood.map(|name| fs::read(store.join(name)).unwrap());
    let before = records();
    let (probe, unread) = (RecordStep::Probe, Scripted::Errno(libc::EIO));
    let rows: [(&[(RecordStep, Scripted)], &str); 2] = [
        (&[(probe, unread)], "shard-1"),
        (&[(probe, Scripted::Pass), (probe, unread)], "watermark"),
    ];
    for (outcomes, name) in rows {
        let (ended, reached) = scripted_run(outcomes, |_| {}, || emptied(&mut lock, &[]));
        let words = format!(
            "soak store: the name {name:?} cannot be looked up in the store directory, and nothing is removed"
        );
        let ended = ended.unwrap_err();
        assert!(ended.starts_with(&words), "{name}: {ended}");
        assert!(
            !reached.iter().any(|(step, _)| *step == RecordStep::Unlink),
            "{name}: no removal was reached"
        );
        assert_eq!(names(&store), stood, "{name}");
        assert_eq!(records(), before, "{name}: no record's bytes changed");
        assert_eq!(fs::read(state.join("authority")).unwrap(), b"record");
    }
    // An entry made under the shard record's name behind the listing: the look resolves to it, and the
    // listing holds no such entry.
    fs::remove_file(store.join("shard-1")).unwrap();
    let made = store.join("shard-1");
    let mut looks = 0;
    let observe = move |step| {
        looks += usize::from(step == RecordStep::Probe);
        if step == RecordStep::Probe && looks == 1 {
            fs::write(&made, b"an entry behind the listing").unwrap();
        }
    };
    let (ended, reached) = scripted_run(&[], observe, || emptied(&mut lock, &[]));
    assert_eq!(
        ended.unwrap_err(),
        "soak store: the name \"shard-1\" resolves to an entry that the store directory's listing does not hold, and nothing is removed"
    );
    assert!(
        !reached.iter().any(|(step, _)| *step == RecordStep::Unlink),
        "no removal was reached"
    );
    assert_eq!(names(&store), stood);
    assert_eq!(fs::read(state.join("authority")).unwrap(), b"record");
    assert_eq!(emptied(&mut lock, &[]), Ok(4), "the reset completes");
    assert_eq!(names(&store), [""; 0]);
    drop(lock);
    remove(&state);
}

/// The refusals and holds that were retained for an authority record go only behind a look that finds the
/// record's name linking nothing. An entry that takes the record's name behind the record's removal, as the
/// look is reached, ends the reset with what was retained, byte for byte, and the store's last entry in
/// place, and so does
/// a look that fails otherwise than by finding nothing; each error says which, and a further reset
/// completes.
#[test]
fn a_reset_keeps_what_was_retained_where_the_authority_record_s_name_links_or_cannot_be_read() {
    let state = state("reset-look");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let store = state.join(STORE_DIR);
    let retained = ["authority-refused-0a1b", "authority-unconfirmed-0a1b"];
    for name in retained.iter().chain(&["authority"]) {
        fs::write(state.join(name), name).unwrap();
    }
    let kept = |row: &str| {
        assert_eq!(names(&store), ["shard-1"], "{row}");
        for name in retained {
            let bytes = fs::read(state.join(name)).ok();
            assert_eq!(bytes.as_deref(), Some(name.as_bytes()), "{row}: {name}");
        }
    };
    let taken = state.join("authority");
    // The look at the authority record's name is the reset's third: the two ahead of it read the store's
    // two names.
    let mut looks = 0;
    let observe = move |step| {
        looks += usize::from(step == RecordStep::Probe);
        if step == RecordStep::Probe && looks == 3 {
            fs::write(&taken, b"an entry behind the record's removal").unwrap();
        }
    };
    let (ended, _) = scripted_run(&[], observe, || emptied(&mut lock, &[]));
    let ended = ended.unwrap_err();
    assert!(
        ended.contains("an entry still resolves as \"authority\" behind the removal")
            && ended.contains("the store's last entry \"shard-1\" stands"),
        "{ended}"
    );
    kept("an entry under the record's name");
    let (probe, unread) = (RecordStep::Probe, Scripted::Errno(libc::EIO));
    let unread = [
        (probe, Scripted::Pass),
        (probe, Scripted::Pass),
        (probe, unread),
    ];
    let (ended, _) = scripted_run(&unread, |_| {}, || emptied(&mut lock, &[]));
    let ended = ended.unwrap_err();
    assert!(
        ended.contains("the name \"authority\" cannot be read behind the removal")
            && ended.contains("the store's last entry \"shard-1\" stands"),
        "{ended}"
    );
    kept("a look that fails");
    assert!(
        !state.join("authority").exists(),
        "the record went ahead of the look"
    );
    assert_eq!(emptied(&mut lock, &[]), Ok(3), "the reset completes");
    assert_eq!(names(&store), [""; 0]);
    for name in retained {
        assert!(!state.join(name).exists(), "{name}");
    }
    drop(lock);
    remove(&state);
}

#[test]
fn each_record_name_the_store_writes_reads_as_its_key_and_another_spelling_reads_as_none() {
    let shard = Shard::new(7).unwrap();
    let keys = [
        Key::Shard(shard),
        Key::Volume(VolumeId::new("vol-0a").unwrap()),
        Key::Page(shard, 0),
        Key::Page(shard, u16::MAX),
        Key::Standbys(crate::failover::standbys::Zone(3)),
        Key::Replacement(shard),
    ];
    for key in keys {
        assert_eq!(
            key_of(name_of(&key).as_bytes()),
            Some(key),
            "{}",
            name_of(&key)
        );
    }
    let refused: [&[u8]; 10] = [
        b"shard-0",
        b"shard-07",
        b"shard-+7",
        b"page-7-65536",
        b"page-7",
        b"page-0-1",
        b"standbys-",
        b"volume-",
        b"replacement-4294967296",
        b"watermark",
    ];
    for name in refused {
        assert_eq!(key_of(name), None, "{}", String::from_utf8_lossy(name));
    }
}

pub(in crate::soak) fn staged(path: &Path, bytes: &[u8]) {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap();
}

#[test]
fn a_create_over_a_cut_staging_record_answers_unknown_and_the_open_names_it() {
    let state = state("staged-cut");
    let lock = lock(&state);
    drop(store_dir(&lock).unwrap());
    let item = Item {
        version: Version::FIRST,
        value: b"the record".to_vec(),
    };
    let cut = slot(0, &item)[..SLOT_HEAD - 1].to_vec();
    let staging = state.join("soak-store/shard-1.tmp");
    staged(&staging, &cut);
    let (dir, owner) = store_dir(&lock).unwrap();
    let mut store = LocalStore::over(dir, owner).unwrap();
    let kept: Vec<String> = store.swept().iter().map(ToString::to_string).collect();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    use crate::bind::record_step::{RecordStep, SCRIPT, Script};
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let written = store.write(&key, &Write::Create(item.value.clone()));
    let reached = SCRIPT.take().unwrap().reached;
    let left = (
        fs::read(&staging).unwrap(),
        state.join("soak-store/shard-1").exists(),
    );
    drop(lock);
    remove(&state);
    assert_eq!(
        kept,
        ["kept the staging entry \"shard-1.tmp\": bytes its record's proof refuses"]
    );
    assert_eq!(written, Outcome::Unknown);
    assert_eq!(
        reached.last(),
        Some(&(RecordStep::Link, None)),
        "{reached:?}"
    );
    assert_eq!(left, (cut, false), "(the staged bytes, a record)");
}

#[test]
fn the_store_s_open_removes_a_whole_and_an_empty_staging_record_and_the_next_create_commits() {
    let state = state("staged-whole");
    let lock = lock(&state);
    drop(store_dir(&lock).unwrap());
    let item = Item {
        version: Version::FIRST,
        value: b"the record".to_vec(),
    };
    let created = Item {
        version: Version::FIRST,
        value: crate::failover::standbys::tests::shard_record(SHARD, 11, None).encode(),
    };
    staged(&state.join("soak-store/shard-1.tmp"), &slot(0, &created));
    staged(&state.join("soak-store/volume-vol-0a.tmp"), b"");
    let (dir, owner) = store_dir(&lock).unwrap();
    let mut store = LocalStore::over(dir, owner).unwrap();
    let kept: Vec<String> = store.swept().iter().map(ToString::to_string).collect();
    let names = |state: &Path| {
        let mut names: Vec<_> = fs::read_dir(state.join("soak-store"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let swept = names(&state);
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let written = store.write(&key, &Write::Create(item.value.clone()));
    let read = store.read(&key).unwrap();
    let after = names(&state);
    drop(lock);
    remove(&state);
    let gone = |name: &str, held: &str| {
        format!("removed the staging entry {name:?}: a file of user {owner} with one name, {held}")
    };
    let whole = format!(
        "{} bytes that its record's proof accepts",
        slot(0, &created).len()
    );
    let mut kept = kept;
    kept.sort();
    assert_eq!(
        (kept, swept),
        (
            vec![
                gone("shard-1.tmp", &whole),
                gone("volume-vol-0a.tmp", "empty")
            ],
            Vec::new()
        )
    );
    assert_eq!(written, Outcome::Committed(Version::FIRST));
    assert_eq!(read, Some(item));
    assert_eq!(after, ["shard-1"]);
}

#[test]
fn a_run_over_a_store_directory_that_a_store_value_holds_is_refused_and_removes_no_staging_file() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script};
    let (state, other) = (state("held-staging"), state("held-staging-other"));
    let first_run = lock(&state);
    let held = store_dir(&first_run).unwrap();
    let mut store = LocalStore::over(held.0, held.1).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let value = crate::failover::standbys::tests::shard_record(SHARD, 11, None).encode();
    let (from, to) = (state.join(STORE_DIR), other.join(STORE_DIR));
    let staging = to.join("shard-1.tmp");
    let second_run = |state: &Path| {
        let state = state.to_owned();
        let run = move || {
            let mut second_run = lock(&state);
            volume_session(&mut second_run, "vol-0a").map(|session| session.epoch().get())
        };
        std::thread::spawn(run).join().unwrap()
    };
    let beside = std::rc::Rc::new(std::cell::RefCell::new(None));
    let (noted, mut paused) = (std::rc::Rc::clone(&beside), true);
    let (moved, staged_at, under) = (to.clone(), staging.clone(), other.clone());
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step == RecordStep::Rename && std::mem::take(&mut paused) {
                fs::rename(&from, &moved).unwrap();
                let refused = second_run(&under);
                noted.replace(Some((refused, staged_at.exists())));
            }
        }),
    }));
    let created = store.write(&key, &Write::Create(value.clone()));
    drop(SCRIPT.take());
    let refusal = format!("soak store: {}", taken(&to).unwrap().1);
    drop(store);
    let _ = fs::remove_file(to.join("shard-1"));
    let first = Item {
        version: Version::FIRST,
        value,
    };
    staged(&staging, &slot(0, &first));
    let control = (second_run(&other), staging.exists());
    drop(first_run);
    remove(&state);
    remove(&other);
    assert_eq!(
        (beside.take(), created),
        (
            Some((Err(refusal), true)),
            Outcome::Committed(Version::FIRST)
        ),
        "the second run's open with whether the first value's staging file stands behind it, and the first \
         value's create"
    );
    assert_eq!(
        control,
        (Ok(2), false),
        "control: behind the first value's drop, the same open takes its session and removes the same staged \
         bytes"
    );
}

#[test]
fn the_store_s_open_keeps_a_staging_record_that_holds_more_than_one_first_version_slot() {
    let state = state("staged-more");
    let lock = lock(&state);
    drop(store_dir(&lock).unwrap());
    let census = crate::failover::standbys::Census::empty(crate::failover::standbys::Zone(1));
    let receipt = crate::failover::loss::tests::receipt();
    let shard = crate::failover::standbys::tests::shard_record(1, 11, None).encode();
    let at = |version, value: Vec<u8>| Item { version, value };
    let later = Version::FIRST.next().unwrap();
    let whole = slot(0, &at(Version::FIRST, census.encode()));
    let trailing = [whole.clone(), b"trailing".to_vec()].concat();
    let mut both = slot(0, &at(Version::FIRST, shard.clone()));
    both.resize(usize::try_from(SECOND).unwrap(), 0);
    both.extend(slot(SECOND, &at(later, shard)));
    let replacement = format!("replacement-{}.tmp", receipt.request.shard.get());
    let rows: [(&str, Vec<u8>, String); 3] = [
        (
            "standbys-1.tmp",
            trailing,
            "bytes its record's proof refuses".to_owned(),
        ),
        (
            &replacement,
            slot(0, &at(later, receipt.encode())),
            "bytes its record's proof refuses".to_owned(),
        ),
        (
            "shard-1.tmp",
            both.clone(),
            format!("{} bytes, past its record's bound", both.len()),
        ),
    ];
    for (name, bytes, _) in &rows {
        staged(&state.join("soak-store").join(name), bytes);
    }
    let control = state.join("soak-store/standbys-2.tmp");
    let other = crate::failover::standbys::Census::empty(crate::failover::standbys::Zone(2));
    staged(&control, &slot(0, &at(Version::FIRST, other.encode())));
    let first_replacement = slot(0, &at(Version::FIRST, receipt.encode()));
    let named = format!("replacement-{}", receipt.request.shard.get());
    assert!(
        KEYED_RECORD.bound >= whole.len() as u64
            && names_key(&key_of(b"standbys-1").unwrap(), &census.encode())
            && names_key(&key_of(named.as_bytes()).unwrap(), &receipt.encode())
            && first_replacement.len() as u64 <= KEYED_RECORD.bound,
        "premise: each refused row's value is one its key's proof accepts at the first version and its own length"
    );
    let (dir, owner) = store_dir(&lock).unwrap();
    let (_, kept) = KeptStaging::parted(LocalStore::over(dir, owner).unwrap().swept());
    let mut kept: Vec<String> = kept.iter().map(ToString::to_string).collect();
    kept.sort();
    let left: Vec<Vec<u8>> = rows
        .iter()
        .map(|(name, ..)| fs::read(state.join("soak-store").join(name)).unwrap())
        .collect();
    let control_stands = control.exists();
    drop(lock);
    remove(&state);
    let mut expected: Vec<String> = rows
        .iter()
        .map(|(name, _, cause)| format!("kept the staging entry {name:?}: {cause}"))
        .collect();
    expected.sort();
    assert_eq!(kept, expected);
    let planted: Vec<Vec<u8>> = rows.into_iter().map(|(_, bytes, _)| bytes).collect();
    assert_eq!(left, planted, "the staged bytes");
    assert!(
        !control_stands,
        "control: the whole first-version census is removed"
    );
}

/// Even with a valid first-version slot checksum, removing a staged create requires the record to match the key in
/// the staging name.
#[test]
fn the_store_s_open_keeps_a_staged_first_slot_whose_record_names_another_key() {
    let state = state("staged-other-key");
    let lock = lock(&state);
    drop(store_dir(&lock).unwrap());
    let first = |value: Vec<u8>| {
        slot(
            0,
            &Item {
                version: Version::FIRST,
                value,
            },
        )
    };
    let shard = |number| crate::failover::standbys::tests::shard_record(number, 11, None).encode();
    let volume = crate::failover::restart::tests::volume_record();
    let page = crate::failover::records::CoveragePage::default().encode();
    let census = |zone| {
        crate::failover::standbys::Census::empty(crate::failover::standbys::Zone(zone)).encode()
    };
    let receipt = crate::failover::loss::tests::receipt();
    let replaced = receipt.request.shard.get();
    let rows = [
        ("shard-1.tmp".to_owned(), first(shard(2)), true),
        ("shard-3.tmp".to_owned(), first(shard(3)), false),
        ("volume-vol-0a.tmp".to_owned(), first(shard(1)), true),
        ("volume-vol-0b.tmp".to_owned(), first(volume.encode()), true),
        (
            format!("volume-{}.tmp", volume.volume.as_str()),
            first(volume.encode()),
            false,
        ),
        ("page-1-0.tmp".to_owned(), first(shard(1)), true),
        ("page-1-1.tmp".to_owned(), first(page), false),
        ("standbys-2.tmp".to_owned(), first(census(1)), true),
        ("standbys-1.tmp".to_owned(), first(census(1)), false),
        (
            format!("replacement-{}.tmp", replaced + 1),
            first(receipt.encode()),
            true,
        ),
        (
            format!("replacement-{replaced}.tmp"),
            first(receipt.encode()),
            false,
        ),
    ];
    for (name, bytes, _) in &rows {
        staged(&state.join("soak-store").join(name), bytes);
    }
    let (dir, owner) = store_dir(&lock).unwrap();
    let (_, kept) = KeptStaging::parted(LocalStore::over(dir, owner).unwrap().swept());
    let mut kept: Vec<String> = kept.iter().map(ToString::to_string).collect();
    kept.sort();
    let left: Vec<Option<Vec<u8>>> = rows
        .iter()
        .map(|(name, ..)| fs::read(state.join("soak-store").join(name)).ok())
        .collect();
    drop(lock);
    remove(&state);
    let mut expected: Vec<String> = rows
        .iter()
        .filter(|(.., held)| *held)
        .map(|(name, ..)| {
            format!("kept the staging entry {name:?}: bytes its record's proof refuses")
        })
        .collect();
    expected.sort();
    assert_eq!(kept, expected);
    let planted: Vec<Option<Vec<u8>>> = rows
        .into_iter()
        .map(|(_, bytes, held)| held.then_some(bytes))
        .collect();
    assert_eq!(
        left, planted,
        "the staged bytes, and no file where the create was removed"
    );
}

#[test]
fn the_watermark_s_open_refuses_a_cut_staged_watermark_by_name_and_removes_a_whole_one() {
    let state = state("staged-watermark");
    let lock = lock(&state);
    let (dir, _) = store_dir(&lock).unwrap();
    let staging = state.join("soak-store/watermark.tmp");
    staged(&staging, b"a cut watermark");
    let refused = HeldLog::in_dir(&dir).err().map(|error| error.to_string());
    let store = fs::canonicalize(state.join("soak-store")).unwrap();
    let kept = fs::read(&staging).unwrap();
    fs::remove_file(&staging).unwrap();
    let mut loaded = Vec::new();
    for whole in [Watermark::default().encode().unwrap(), Vec::new()] {
        staged(&staging, &whole);
        let mut log = HeldLog::in_dir(&dir).unwrap();
        let removed = !staging.exists();
        log.record(&Watermark::default()).unwrap();
        loaded.push((removed, log.load().unwrap() == Watermark::default()));
    }
    drop(lock);
    remove(&state);
    let named = format!(
        "kept the staging entry \"watermark.tmp\" in {}: bytes its record's proof refuses; see \
         RB-bind-volume step 3",
        store.display()
    );
    assert_eq!(refused, Some(named));
    assert_eq!(kept, b"a cut watermark");
    assert_eq!(
        loaded,
        [(true, true), (true, true)],
        "(removed, the next record loads)"
    );
}

/// The store's open beside a file at each of two displaced names. At the watermark's stands a log whose marks
/// the watermark lacks, which the open's reload reads and refuses over. At a store record's stands a whole
/// record of the store, another zone's census at its first version in one slot, under `standbys-2.displaced`:
/// the store's sweep reads names by their key, a displaced name is no key, and the same bytes under
/// `standbys-2.tmp` would be a staged create that the sweep removes. The sweep of the store's records keeps
/// no entry, and a watch on the store directory, read ahead of the case's own reads, shows that the open,
/// the watermark's own open and the sweep do not touch the store record's file: a sweep that read the entry
/// and dropped its bytes would leave it standing. Each file holds its bytes, and its name links the file
/// laid there, by a descriptor the case holds across the opens, with its one name.
#[test]
fn the_store_s_open_refuses_over_a_log_at_the_displaced_name_whose_marks_its_watermark_lacks() {
    const THIRD: &[u8] = include_bytes!("../storage/store/fixtures/watermark-v3.marks");
    let state = state("displaced-watermark");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let store = state.join(STORE_DIR);
    let displaced = store.join("watermark.displaced");
    let census = crate::failover::standbys::Census::empty(crate::failover::standbys::Zone(2));
    let census = Item {
        version: Version::FIRST,
        value: census.encode(),
    };
    let entries = [
        ("watermark.displaced", THIRD.to_vec()),
        ("standbys-2.displaced", slot(0, &census)),
    ];
    let laid = entries.each_ref().map(|(name, bytes)| {
        staged(&store.join(name), bytes);
        fs::File::open(store.join(name)).unwrap()
    });
    let mut watch = Watch::of(&store);
    let opened = volume_session(&mut lock, "vol-0a").map(drop);
    let (dir, owner) = store_dir(&lock).unwrap();
    let loaded = HeldLog::in_dir(&dir)
        .map(|log| log.load().is_ok())
        .map_err(|error| error.to_string());
    let kept = LocalStore::over(dir, owner).unwrap().swept();
    let kept: Vec<String> = kept.iter().map(ToString::to_string).collect();
    let touched = watch.touched().contains("standbys-2.displaced");
    let left = std::array::from_fn::<_, 2, _>(|at| {
        let (name, bytes) = &entries[at];
        let path = store.join(name);
        let held = fs::read(&path).ok().map(|held| &held == bytes);
        (held, crate::bind::fixture::laid(&path, &laid[at]))
    });
    let read = watch.touched().contains("standbys-2.displaced");
    let bytes = fs::read(state.join("soak-store/watermark")).unwrap();
    fs::write(&displaced, bytes).unwrap();
    let covered = volume_session(&mut lock, "vol-0a").map(drop);
    // Whether the entry is gone, with no link followed: a link whose target is gone is an entry.
    let cleared = match fs::symlink_metadata(&displaced) {
        Ok(_) => false,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    };
    drop(lock);
    remove(&state);
    let named = "soak watermark: the displaced name \"watermark.displaced\" holds an entry";
    assert!(
        opened.as_ref().is_err_and(|line| line.starts_with(named)),
        "the next run's open: {opened:?}"
    );
    assert_eq!(
        (covered, cleared),
        (Ok(()), true),
        "a run over an entry there that holds the watermark's own marks: its open, and whether it removed the entry"
    );
    assert_eq!(loaded, Ok(true), "the watermark's own open and its load");
    assert_eq!(
        kept,
        Vec::<String>::new(),
        "the sweep of the store's records"
    );
    assert_eq!(
        left,
        [(Some(true), Some((true, 1))); 2],
        "each displaced name's file: its bytes, and whether its name links the file laid there with its \
         one name"
    );
    assert_eq!(
        (touched, read),
        (false, true),
        "(whether the opens and the sweep touched the store record's displaced file, control: whether the \
         watch reports the case's own read of it)"
    );
}

/// The store's open over a store with no shard record and no watermark, beside an entry at the watermark's
/// displaced name. A first run seeds the watermark only where that name links nothing or a log with no mark,
/// which the reload over the seeded watermark removes. The committed format 3 file holds marks, so beside it
/// the open refuses ahead of the seed: the store directory holds that one entry, whose name links the file
/// laid there, by a descriptor the case holds across the open, with its one name and its bytes, and the line
/// gives the store's restore and no move of the entry. A first run that seeded beside the entry would leave
/// an empty watermark, over which the reload's refusal tells the operator to move the marked log aside once
/// that watermark is shown to hold what its owner last wrote. Control: beside a log with no mark the open is
/// a first run, and the entry is gone behind it.
#[test]
fn a_first_run_seeds_no_watermark_beside_a_log_at_the_displaced_name_that_holds_marks() {
    const MARKED: &[u8] = include_bytes!("../storage/store/fixtures/watermark-v3.marks");
    let unmarked = Watermark::default().encode().unwrap();
    let opened_beside = |name: &str, entry: &[u8]| {
        let state = state(name);
        let mut lock = lock(&state);
        store_dir(&lock).unwrap();
        let store = state.join(STORE_DIR);
        let displaced = store.join("watermark.displaced");
        staged(&displaced, entry);
        let held = fs::File::open(&displaced).unwrap();
        let opened = volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get());
        let kept = fs::read(&displaced).ok().map(|read| read == entry);
        let laid = crate::bind::fixture::laid(&displaced, &held);
        let left = (names(&store), kept, laid);
        drop(lock);
        remove(&state);
        (opened, left)
    };
    let refused = "soak store: the watermark is absent while its displaced name \"watermark.displaced\" \
                   holds an entry that is not shown to be a log with no mark, so nothing was seeded: keep \
                   that file as it stands and start no owner over the store; restore the soak store that \
                   last attached this volume, or bind a replacement volume into a new state directory";
    assert_eq!(
        opened_beside("first-run-displaced-marked", MARKED),
        (
            Err(refused.to_owned()),
            (
                vec!["watermark.displaced".to_owned()],
                Some(true),
                Some((true, 1))
            )
        ),
        "beside a log that holds marks: (the open's line; the store directory's entries, whether the entry \
         holds its bytes, and whether its name links the file laid there with its one name)"
    );
    let (opened, (stands, ..)) = opened_beside("first-run-displaced-unmarked", &unmarked);
    let named = |name: &str| stands.iter().any(|entry| entry == name);
    assert_eq!(
        (opened, named("watermark"), named("watermark.displaced")),
        (Ok(2), true, false),
        "control, beside a log with no mark: (a first run's session epoch; whether the watermark stands; \
         whether the entry stands behind the open)"
    );
}

/// The store's open over an entry at the watermark's displaced name that its reload keeps, a log of marks
/// the watermark lacks: the reload refuses over the entry, and the open's line holds the record writer's
/// refusal, which tells the move of the entry only once the record is shown to hold what its owner last
/// wrote and names no place for it, with the store's step behind it. Under that condition the step is the
/// one a reset's refusal over such an entry gives, less the reset's own run: a rename to an unused name on
/// the store's file system, outside the store directory and in a place that a lab build's reset does not
/// empty, and a sync of both directories. The reload
/// meets the entry on two roads, and the line ends in the step on both: beside a watermark of format 2 the
/// move of the conversion's file finds the name taken, and beside a watermark of format 3 the link of the
/// reload's copy does. The step follows that refusal alone. A link of a conversion's staging file that
/// fails over an entry is an error of the same kind, and its line ends at the writer's text.
#[test]
fn the_store_s_open_over_a_taken_displaced_name_sends_the_moved_entry_out_of_the_store_directory() {
    const AHEAD: &[u8] = include_bytes!("../storage/store/fixtures/watermark-v3.marks");
    let renewed = unmarked_format_3();
    let converted = format_2_of(&renewed);
    let opened_over = |name: &str, watermark: &[u8], entry: Option<&[u8]>, link: Option<i32>| {
        let (state, mut lock) = shardless(name);
        let store = state.join(STORE_DIR);
        fs::remove_file(store.join("watermark")).unwrap();
        staged(&store.join("watermark"), watermark);
        if let Some(entry) = entry {
            staged(&store.join("watermark.displaced"), entry);
        }
        let linked: Vec<_> = link
            .map(|errno| (RecordStep::Link, Scripted::Errno(errno)))
            .into_iter()
            .collect();
        let (opened, _) = scripted_run(
            &linked,
            |_| {},
            || volume_session(&mut lock, "vol-0a").map(drop),
        );
        drop(lock);
        remove(&state);
        opened
    };
    let named = "soak watermark: the displaced name \"watermark.displaced\" holds an entry, and this write \
                 changed nothing";
    let condition = "only once the record is shown to hold what its owner last wrote";
    let told = [
        ("displaced-open-line-converted", &converted),
        ("displaced-open-line-renewed", &renewed),
    ]
    .map(|(name, watermark)| {
        let refused = opened_over(name, watermark, Some(AHEAD), None).unwrap_err();
        let (text, step) = refused.rsplit_once("; ").expect("a step behind the text");
        (
            text.starts_with(named),
            text.contains(condition),
            step.to_owned(),
        )
    });
    let step = "under the condition above and no other, rename that entry to an unused name on the store's \
                file system, outside the store directory and in a place that a lab build's reset does not \
                empty, and sync the store directory and the directory of the new name";
    assert_eq!(
        told,
        [(true, true, step.to_owned()), (true, true, step.to_owned())],
        "(beside a watermark of format 2, which the reload converts; beside one of format 3, which it \
         renews): whether the line opens with the writer's refusal, whether the refusal states the move's \
         condition, and the step behind it"
    );
    let staging = opened_over(
        "displaced-open-line-staging",
        &converted,
        None,
        Some(libc::EEXIST),
    );
    assert_eq!(
        staging,
        Err(
            "soak watermark: the staging name \"watermark.tmp\" holds an entry this write did not make; \
             the write leaves that entry and the record as they stand"
                .to_owned()
        ),
        "control: the line of a conversion's staging link that fails over an entry"
    );
}

#[test]
fn a_fifo_at_a_record_s_name_takes_no_data_open_from_the_store_s_read_or_its_exact_write() {
    let state = state("record-fifo");
    let lock = lock(&state);
    let (dir, owner) = store_dir(&lock).unwrap();
    let mut store = LocalStore::over(dir, owner).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let record = state.join("soak-store/shard-1");
    crate::bind::fixture::make_fifo(&record);
    let tells = crate::bind::fixture::watch_tells_a_pin(&record);
    let mut read = None;
    let read_opened = crate::bind::fixture::data_opened(&record, || {
        read = Some(store.read(&key).is_err());
    });
    let mut written = None;
    let write_opened = crate::bind::fixture::data_opened(&record, || {
        let exact = Write::Exact {
            expect: Version::FIRST,
            value: b"the record".to_vec(),
        };
        written = Some(store.write(&key, &exact));
    });
    drop(lock);
    remove(&state);
    assert!(tells, "{}", crate::bind::fixture::NO_WATCH);
    assert_eq!(
        (read_opened, write_opened),
        (false, false),
        "(the read, the write) opened the FIFO"
    );
    assert_eq!(read, Some(true), "the read refuses the FIFO");
    assert_eq!(written, Some(Outcome::NotCommitted(Refusal::Unsent)));
}

/// A staged create is one slot at offset 0 that holds the first version and ends the file. The store's open
/// keeps a staged slot of a later version and a staged first slot with bytes behind it, each under the record's
/// bound, and removes the whole create beside them.
#[test]
fn the_store_s_open_keeps_a_staged_slot_of_a_later_version_and_one_with_bytes_behind_it() {
    let state = state("staged-later");
    let lock = lock(&state);
    drop(store_dir(&lock).unwrap());
    let shard = |number| crate::failover::standbys::tests::shard_record(number, 11, None).encode();
    let at = |version, value: Vec<u8>| slot(0, &Item { version, value });
    let later = Version::FIRST.next().unwrap();
    let mut trailed = at(Version::FIRST, shard(2));
    trailed.extend_from_slice(&[0; 8]);
    let rows = [
        ("shard-1.tmp", at(later, shard(1)), true),
        ("shard-2.tmp", trailed, true),
        ("shard-3.tmp", at(Version::FIRST, shard(3)), false),
    ];
    for (name, bytes, _) in &rows {
        staged(&state.join("soak-store").join(name), bytes);
    }
    let (dir, owner) = store_dir(&lock).unwrap();
    let (_, kept) = KeptStaging::parted(LocalStore::over(dir, owner).unwrap().swept());
    let mut kept: Vec<String> = kept.iter().map(ToString::to_string).collect();
    kept.sort();
    let left: Vec<Option<Vec<u8>>> = rows
        .iter()
        .map(|(name, ..)| fs::read(state.join("soak-store").join(name)).ok())
        .collect();
    drop(lock);
    remove(&state);
    let mut expected: Vec<String> = rows
        .iter()
        .filter(|(.., held)| *held)
        .map(|(name, ..)| {
            format!("kept the staging entry {name:?}: bytes its record's proof refuses")
        })
        .collect();
    expected.sort();
    assert_eq!(kept, expected);
    let planted: Vec<Option<Vec<u8>>> = rows
        .into_iter()
        .map(|(_, bytes, held)| held.then_some(bytes))
        .collect();
    assert_eq!(
        left, planted,
        "the staged bytes, and no file where the create was removed"
    );
}

#[test]
fn a_reset_removes_the_label_record_and_refuses_one_it_cannot_open_with_nothing_removed() {
    let state = state("reset-label");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let store = state.join(STORE_DIR);
    Mappings::write_private(&store.join("label"), b"kestrike-soak-label 1\nnone ").unwrap();
    let all = ["label", "page-1-0", "shard-1", "watermark"];
    assert_eq!(names(&store), all);
    let listed = fs::read(store.join("label")).unwrap();
    fs::set_permissions(store.join("label"), fs::Permissions::from_mode(0o644)).unwrap();
    let refused = emptied(&mut lock, &[]).unwrap_err();
    assert!(
        refused.contains("the label record") && refused.contains("nothing is removed"),
        "{refused}"
    );
    assert_eq!(names(&store), all, "the refusal removed no entry");
    assert_eq!(fs::read(store.join("label")).unwrap(), listed);
    fs::set_permissions(store.join("label"), fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(emptied(&mut lock, &[]), Ok(4));
    assert!(
        names(&store).is_empty(),
        "the reset removed the label record"
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_label_record_reads_in_its_one_form_and_a_format_beside_no_shard_record_refuses_the_open() {
    let state = state("label-forms");
    let mut lock = lock(&state);
    volume_session(&mut lock, "vol-0a").unwrap();
    let label = state.join(STORE_DIR).join("label");
    let (dir, owner) = store_dir(&lock).unwrap();
    let read = |text: &str| {
        Mappings::write_private(&label, text.as_bytes()).unwrap();
        VolumeLabel::read(&dir, owner).map_err(|error| error.kind())
    };
    let (id, held) = ("ab".repeat(16), FormatId([0xAB; 16]));
    let forms = [
        (format!("none {}", "0".repeat(32)), StoreLabel::Nothing),
        (format!("pending {id}"), StoreLabel::Pending(held)),
        (format!("committed {id}"), StoreLabel::Committed(held)),
    ];
    for (line, kept) in forms {
        let text = format!("kestrike-soak-label 1\n{line}\n");
        assert_eq!(read(&text), Ok(Some(kept)), "{line}");
    }
    let whole = format!("kestrike-soak-label 1\ncommitted {id}\n");
    let refused = [
        whole.to_uppercase(),
        whole.replace(&id, &id.to_uppercase()),
        whole.replace(&id, &format!("+{}", &id[1..])),
        whole.replace(&id, &id[2..]),
        whole.replace(&id, &"0".repeat(32)),
        whole.replace("committed", "none"),
        whole.replace("committed", "adopted"),
        whole.replace("committed ", "committed  "),
        whole.replace("label 1", "label 2"),
        whole.trim_end().to_owned(),
        format!("{whole}\n"),
        format!("{whole}{}", "x".repeat(64)),
        String::new(),
    ];
    for text in refused {
        let read = read(&text);
        assert_eq!(read, Err(io::ErrorKind::InvalidData), "{text:?}");
    }
    drop(lock);
    remove(&state);
    let state = self::state("label-no-shard");
    let mut lock = self::lock(&state);
    let store = state.join(STORE_DIR);
    DirBuilder::new().mode(0o700).create(&store).unwrap();
    let label = store.join("label");
    Mappings::write_private(&label, whole.as_bytes()).unwrap();
    let (dir, owner) = store_dir(&lock).unwrap();
    let volume = VolumeId::new("vol-0a").unwrap();
    let opened = open_typed(dir, owner, &volume, (Reach::Shared, true));
    assert_eq!(
        opened.map_err(Unopened::text).err(),
        Some(format!(
            "soak store: the label record names a format while shard {SHARD} is absent; {RESTORE}"
        ))
    );
    assert_eq!(fs::read_to_string(&label).unwrap(), whole);
    assert!(
        !store.join("shard-1").exists(),
        "the refused open made a shard record"
    );
    let refused = emptied(&mut lock, &[]).unwrap_err();
    assert!(
        refused.contains("the next open refuses this store for its label record")
            && refused.contains("nothing is removed")
            && refused.ends_with(RESTORE),
        "{refused}"
    );
    assert_eq!(fs::read_to_string(&label).unwrap(), whole);
    let none = format!("kestrike-soak-label 1\nnone {}\n", "0".repeat(32));
    Mappings::write_private(&label, none.as_bytes()).unwrap();
    assert!(emptied(&mut lock, &[]).is_ok());
    assert!(names(&store).is_empty(), "the reset removed the label");
    drop(lock);
    remove(&state);
}

#[test]
fn a_create_leaves_a_record_another_program_put_at_its_name_behind_the_create_s_read_and_answers_its_condition()
 {
    use crate::bind::record_step::{RecordStep, scripted_run};

    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let item = |owner| Item {
        version: Version::FIRST,
        value: crate::failover::standbys::tests::shard_record(SHARD, owner, None).encode(),
    };
    let (ours, theirs) = (item(11), item(12));
    let whose = |read: Result<Option<Item>, Unavailable>| {
        read.map(|item| match item {
            Some(item) if item == ours => "this store's",
            Some(item) if item == theirs => "another program's",
            Some(_) => "a third record",
            None => "no record",
        })
    };
    let names = |state: &Path| {
        let mut names: Vec<_> = fs::read_dir(state)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let mut seen = Vec::new();
    for (row, taken) in [("taken", true), ("control", false)] {
        let state = state(&format!("create-{row}"));
        let record = state.join("shard-1");
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let put_inode = std::rc::Rc::new(std::cell::Cell::new(None));
        let (noted, at, bytes, mut free) = (
            std::rc::Rc::clone(&put_inode),
            record.clone(),
            slot(0, &theirs),
            taken,
        );
        let put = move |step| {
            if step == RecordStep::Rename && std::mem::take(&mut free) {
                staged(&at, &bytes);
                noted.set(Some(fs::metadata(&at).unwrap().ino()));
            }
        };
        let create = Write::Create(ours.value.clone());
        let (created, _) = scripted_run(&[], put, || store.write(&key, &create));
        let stood = put_inode
            .get()
            .map(|inode| inode == fs::metadata(&record).unwrap().ino());
        let left = names(&state);
        let mut read = || {
            let (read, reached) = scripted_run(&[], |_| {}, || store.read(&key));
            let synced = reached
                .iter()
                .any(|(step, _)| *step == RecordStep::DirectorySync);
            (whose(read), synced)
        };
        let reads = [read(), read()];
        let again = store.write(&key, &create);
        drop(store);
        staged(&state.join("shard-1.tmp"), &slot(0, &ours));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let (removed, kept) = crate::bind::KeptStaging::parted(store.swept());
        let kept: Vec<String> = kept.iter().map(ToString::to_string).collect();
        let swept = (
            (removed.len(), kept),
            names(&state),
            whose(store.read(&key)),
        );
        drop(store);
        remove(&state);
        seen.push((row, created, stood, left, reads, again, swept));
    }
    let condition = Outcome::NotCommitted(Refusal::Condition);
    let record = || vec![std::ffi::OsString::from("shard-1")];
    assert_eq!(
        seen,
        [
            (
                "taken",
                condition,
                Some(true),
                record(),
                [
                    (Ok("another program's"), true),
                    (Ok("another program's"), false)
                ],
                condition,
                ((1, Vec::new()), record(), Ok("another program's"))
            ),
            (
                "control",
                Outcome::Committed(Version::FIRST),
                None,
                record(),
                [(Ok("this store's"), false), (Ok("this store's"), false)],
                condition,
                ((1, Vec::new()), record(), Ok("this store's"))
            ),
        ],
        "a create whose read found no record, with a record put at its name as its rename is reached, and \
         the ordinary first create: the create's answer; whether the name links the file that was put there; \
         the directory's names; two reads of the key, each with whether it synced the directory; a second \
         create; and, with the create's staged file standing beside the record as a crash behind the \
         refusal leaves it, how many entries the next store value's sweep removes and which it keeps, the \
         names behind it and its read"
    );
}

#[test]
fn a_first_run_leaves_a_watermark_another_program_put_at_its_name_behind_the_run_s_read_and_refuses_its_open()
 {
    use crate::bind::record_step::{RecordStep, scripted_run};

    let other = state("seed-other");
    let mut other_lock = lock(&other);
    let (dir, _) = store_dir(&other_lock).unwrap();
    FileLog::new(dir.at("watermark"))
        .unwrap()
        .record(&Watermark::default())
        .unwrap();
    drop(dir);
    let empty = fs::read(other.join("soak-store/watermark")).unwrap();
    volume_session(&mut other_lock, "vol-0a").unwrap();
    let marked = fs::read(other.join("soak-store/watermark")).unwrap();
    drop(other_lock);
    remove(&other);
    assert_ne!(empty, marked, "premise: the first run recorded a mark");
    let names = |state: &Path| {
        let mut names: Vec<_> = fs::read_dir(state.join(STORE_DIR))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let mut seen = Vec::new();
    for (row, taken) in [("taken", true), ("control", false)] {
        let state = state(&format!("seed-{row}"));
        let mut lock = lock(&state);
        let watermark = state.join("soak-store/watermark");
        let put_inode = std::rc::Rc::new(std::cell::Cell::new(None));
        let (noted, at, bytes, mut free) = (
            std::rc::Rc::clone(&put_inode),
            watermark.clone(),
            marked.clone(),
            taken,
        );
        let put = move |step| {
            if step == RecordStep::Rename && std::mem::take(&mut free) {
                staged(&at, &bytes);
                noted.set(Some(fs::metadata(&at).unwrap().ino()));
            }
        };
        let session = |session: Session| (session.generation().get(), session.epoch().get());
        let (first, _) = scripted_run(&[], put, || volume_session(&mut lock, "vol-0a"));
        let stood = put_inode.get().map(|inode| {
            inode == fs::metadata(&watermark).unwrap().ino()
                && fs::read(&watermark).unwrap() == marked
        });
        let left = names(&state);
        staged(&state.join("soak-store/watermark.tmp"), &empty);
        let next = volume_session(&mut lock, "vol-0a").map(session);
        let swept = names(&state);
        drop(lock);
        remove(&state);
        seen.push((row, first.map(session), stood, left, next, swept));
    }
    let took =
        "soak watermark: the record's name is taken, and the entry under it stands as it stood"
            .to_owned();
    let marked_absent = format!(
        "soak store: shard {SHARD} is absent while the watermark holds its mark; {RESTORE}"
    );
    let log = || vec![std::ffi::OsString::from("watermark")];
    let run = || -> Vec<std::ffi::OsString> {
        vec!["page-1-0".into(), "shard-1".into(), "watermark".into()]
    };
    assert_eq!(
        seen,
        [
            (
                "taken",
                Err(took),
                Some(true),
                log(),
                Err(marked_absent),
                log()
            ),
            ("control", Ok((1, 2)), None, run(), Ok((1, 4)), run()),
        ],
        "a first run whose read found no watermark, with a watermark that holds a mark of shard 1 put at \
         the name as the seed's rename is reached, and the ordinary first run: the run's answer; whether \
         the name links the file that was put there, with its bytes; the store directory's names; and, \
         with the seed's staged file standing beside the watermark as a crash behind the refusal leaves \
         it, the next run's answer and the names behind it"
    );
}

fn layout_of(units: u64) -> crate::failover::records::Layout {
    crate::failover::records::Layout {
        units,
        slots: 4,
        slot_units: 403,
        entries: 16_448,
    }
}

fn volume_bytes(volume: &str, units: u64) -> Vec<u8> {
    let record = crate::failover::records::VolumeRecord {
        volume: VolumeId::new(volume).unwrap(),
        layout: layout_of(units),
        ..crate::failover::fresh::tests::volume_record()
    };
    record.encode()
}

fn bound_to(volume: &str) -> NvmeBinding {
    NvmeBinding {
        volume: volume.to_owned(),
        ..crate::bind::mappings_tests::sample(None).nvme.unwrap()
    }
}

#[test]
fn a_lookup_ahead_of_the_plan_reads_the_layout_of_its_volume_s_record_beside_a_held_store_and_none_where_no_record_stands()
 {
    let state = state("plan-lookup");
    let (own, other) = (bound_to("vol-0a"), bound_to("vol-0b"));
    assert_eq!(recorded_layout(&state.join("absent"), &own), Ok(None));
    assert_eq!(recorded_layout(&state, &own), Ok(None));
    let mut held = lock(&state);
    volume_session(&mut held, "vol-0a").unwrap();
    assert_eq!(recorded_layout(&state, &own), Ok(None));
    let (dir, owner) = store_dir(&held).unwrap();
    let mut store = LocalStore::over(dir, owner).unwrap();
    let key = Key::Volume(VolumeId::new("vol-0a").unwrap());
    assert_eq!(
        store.write(&key, &Write::Create(volume_bytes("vol-0a", 18_008))),
        Outcome::Committed(Version::FIRST)
    );
    // The owner lock and the store directory's lock are both held here.
    assert_eq!(recorded_layout(&state, &own), Ok(Some(layout_of(18_008))));
    assert_eq!(recorded_layout(&state, &other), Ok(None));
    let later = Write::Exact {
        expect: Version::FIRST,
        value: volume_bytes("vol-0a", 67_160),
    };
    assert!(matches!(store.write(&key, &later), Outcome::Committed(_)));
    assert_eq!(recorded_layout(&state, &own), Ok(Some(layout_of(67_160))));
    assert_eq!(
        recorded_layout(&state, &bound_to("0a")),
        Err("soak store: the mappings' volume ID".to_owned())
    );
    drop(store);
    drop(held);
    remove(&state);
}

#[test]
fn a_lookup_ahead_of_the_plan_refuses_a_record_it_cannot_read_whole_as_its_volume_s() {
    const READ: &str = "soak store: the volume record ahead of the plan";
    let state = state("plan-lookup-refused");
    let own = bound_to("vol-0a");
    let mut held = lock(&state);
    volume_session(&mut held, "vol-0a").unwrap();
    let (dir, owner) = store_dir(&held).unwrap();
    let mut store = LocalStore::over(dir, owner).unwrap();
    let key = Key::Volume(VolumeId::new("vol-0a").unwrap());
    // A record of another volume under this volume's name.
    assert_eq!(
        store.write(&key, &Write::Create(volume_bytes("vol-0b", 18_008))),
        Outcome::Committed(Version::FIRST)
    );
    assert_eq!(
        recorded_layout(&state, &own),
        Err(format!(
            "{READ}: the record names another volume than vol-0a"
        ))
    );
    // An item that is no volume record.
    let path = store.path(&key);
    let item = Item {
        version: Version::FIRST,
        value: b"no record".to_vec(),
    };
    Mappings::write_bytes(&path, &slot(0, &item)).unwrap();
    let refused = recorded_layout(&state, &own).unwrap_err();
    assert!(
        refused.starts_with(&format!("{READ}: ")) && !refused.contains("names another"),
        "{refused}"
    );
    // A file whose slots hold no item.
    Mappings::write_bytes(&path, b"torn").unwrap();
    let refused = recorded_layout(&state, &own).unwrap_err();
    assert!(refused.starts_with(&format!("{READ}: ")), "{refused}");
    // A whole record in a file of another mode.
    Mappings::write_bytes(
        &path,
        &slot(
            0,
            &Item {
                version: Version::FIRST,
                value: volume_bytes("vol-0a", 18_008),
            },
        ),
    )
    .unwrap();
    assert_eq!(recorded_layout(&state, &own), Ok(Some(layout_of(18_008))));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let refused = recorded_layout(&state, &own).unwrap_err();
    assert!(refused.starts_with(&format!("{READ}: ")), "{refused}");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    drop(store);
    drop(held);
    remove(&state);
}
