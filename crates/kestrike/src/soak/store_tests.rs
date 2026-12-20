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
use crate::failover::records::Record;
use crate::storage::store::Tracked;

#[path = "store_failed_sync_tests.rs"]
pub(super) mod failed_sync;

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
    Held::acquire(state).unwrap()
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
    assert!(
        volume_session(&mut lock, "vol-0b")
            .unwrap_err()
            .contains("not vol-0b")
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
    assert!(error.contains("soak watermark"), "{error}");
    assert_eq!(fs::read(&watermark).unwrap(), corrupt);
    assert!(!shard.exists());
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

fn rewrite_shard(lock: &OwnerLock, rewrite: impl FnOnce(&[u8]) -> Vec<u8>) {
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
    assert!(error.contains("Regression"), "{error}");
    assert_eq!(fs::read(&shard).unwrap(), earlier);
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
    assert!(
        volume_session(&mut lock, "vol-0a").is_err(),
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
    Mappings::write_bytes(&shard, &vec![0; past]).unwrap();
    assert!(
        volume_session(&mut lock, "vol-0a").is_err(),
        "an oversized record"
    );
    Mappings::write_bytes(&shard, &held).unwrap();
    fs::set_permissions(&shard, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        volume_session(&mut lock, "vol-0a").is_err(),
        "a record of another mode"
    );
    fs::set_permissions(&shard, fs::Permissions::from_mode(0o600)).unwrap();
    volume_session(&mut lock, "vol-0a").unwrap();

    let store = state.join("soak-store");
    fs::set_permissions(&store, fs::Permissions::from_mode(0o750)).unwrap();
    let error = volume_session(&mut lock, "vol-0a").unwrap_err();
    assert!(error.contains("private directory"), "{error}");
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

/// A FIFO, a symbolic link or a file past the load limit in the watermark's place refuses the run, the FIFO
/// without blocking, and the shard record keeps its bytes.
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
    assert!(
        volume_session(&mut lock, "vol-0a").is_err(),
        "a FIFO watermark"
    );
    fs::remove_file(&watermark).unwrap();
    let elsewhere = state.join("elsewhere");
    fs::write(&elsewhere, &held.0).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &watermark).unwrap();
    assert!(
        volume_session(&mut lock, "vol-0a").is_err(),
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
    assert!(
        volume_session(&mut lock, "vol-0a").is_err(),
        "an oversized watermark"
    );
    assert_eq!(fs::read(&shard).unwrap(), held.1);
    Mappings::write_bytes(&watermark, &held.0).unwrap();
    assert_eq!(
        volume_session(&mut lock, "vol-0a").unwrap().epoch().get(),
        4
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
        Err("soak store: invalid data".to_owned()),
        "control: a record under one name whose slots hold no item"
    );
    drop(lock);
    remove(&state);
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
fn a_name_linked_or_replaced_after_a_read_s_open_refuses_the_read_ahead_of_its_write_back() {
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let other = Key::Shard(Shard::new(SHARD + 1).unwrap());
    let sync = SlotStep::Sync;
    let wrote = SlotStep::Write {
        at: 0,
        len: SLOT_HEAD + 1,
    };
    let mut seen = Vec::new();
    for case in [
        "linked",
        "renamed aside",
        "linked and replaced",
        "failed write-back",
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
        let (steps, mut failing) = (std::rc::Rc::clone(&heard), case == "failed write-back");
        SLOT_STEPS.set(Some(Box::new(move |_, step| {
            if let Some(change) = change.take() {
                change();
            }
            steps.borrow_mut().push(step);
            if failing && matches!(step, SlotStep::Write { .. }) {
                failing = false;
                return Err(io::Error::from_raw_os_error(libc::EIO));
            }
            Ok(())
        })));
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let text = |item: Item| String::from_utf8(item.value).unwrap();
        let first = (store.read(&key).map(|item| item.map(text)), heard.take());
        match case {
            "linked" => fs::remove_file(&aside).unwrap(),
            "renamed aside" | "linked and replaced" => fs::rename(&aside, &record).unwrap(),
            _ => {}
        }
        let second = (store.read(&key).map(|item| item.map(text)), heard.take());
        drop(SLOT_STEPS.take());
        seen.push((case, first, second));
        remove(&state);
    }
    let held = || Ok(Some("a".to_owned()));
    let refused = |steps| (Err(Unavailable), steps);
    let settling = (held(), vec![sync, wrote, sync]);
    assert_eq!(
        seen,
        [
            ("linked", refused(vec![sync]), settling.clone()),
            ("renamed aside", refused(vec![sync]), settling.clone()),
            ("linked and replaced", refused(vec![sync]), settling.clone()),
            (
                "failed write-back",
                refused(vec![sync, wrote]),
                settling.clone()
            ),
            ("control", settling, (held(), vec![sync])),
        ],
        "a store's first read of a record whose name changes inside the read's first data sync, or whose \
         write-back fails, and its next read under the restored name, each with its slot steps"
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
    let env = [(HELD, state.to_str().unwrap())];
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
fn a_settling_read_admits_no_second_store_value_at_any_of_its_slot_steps() {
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
    let (noted, held) = (std::rc::Rc::clone(&paused), state.clone());
    SLOT_STEPS.set(Some(Box::new(move |_, step| {
        noted.borrow_mut().push((step, second(&held)));
        Ok(())
    })));
    let read = reader.read(&key);
    drop(SLOT_STEPS.take());
    let record = failed_sync::record_of(&File::open(state.join("shard-1")).unwrap());
    let refused = taken(&state);
    drop(reader);
    let behind = second(&state);
    remove(&state);
    let wrote = SlotStep::Write {
        at: SECOND,
        len: SLOT_HEAD + 3,
    };
    assert_eq!(
        (paused.take(), read, record, behind),
        (
            [SlotStep::Sync, wrote, SlotStep::Sync]
                .map(|step| (step, refused.clone()))
                .to_vec(),
            Ok(Some(two.clone())),
            Some(two),
            None
        ),
        "each slot step of a settling read with the second construction made at it, the read, the record the \
         file holds behind it, and a construction behind the reader's drop"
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
    for (case, faulted) in [("look and sync", true), ("look", false)] {
        let state = state(&format!("unlooked-{}", case.replace(' ', "-")));
        let fault = sync_fault(&state);
        SCRIPT.set(Some(Script {
            outcomes: Vec::from_iter(faulted.then_some((RecordStep::DirectorySync, fault))),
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
        ],
        "a create whose look at the record's name behind the rename fails, with the create's directory sync \
         failed or passed: the create, a read, an exact write, the directory syncs reached and the scripted \
         outcomes left unreached. Behind the failed sync the key is refused with no further sync; behind the \
         passing one the read syncs the directory once more and settles the key"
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
fn an_exact_write_whose_base_write_back_fails_is_unsent_and_leaves_the_other_slot_unwritten() {
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let exact = |expect: u64, text: &str| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: text.as_bytes().to_vec(),
    };
    let (sync, len) = (SlotStep::Sync, SLOT_HEAD + 3);
    let wrote = |at| SlotStep::Write { at, len };
    let mut seen = Vec::new();
    for (case, fails) in [("base write", 2), ("base sync", 3), ("control", 0)] {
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
        drop(writer);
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
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let written = (store.write(&key, &exact(2, "six")), heard.take());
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
                six
            ),
        ],
        "an exact write at version 2 through a store value that has not settled the record, whose base slot \
         stands at the second offset: the write with the slot steps it reached, the step that fails being its \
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

fn second_single_reach_create(state: &Path, reach: Reach) -> Result<(), StoreError> {
    let mut lock = lock(state);
    let Opened { mut client, .. } = volume_open(&mut lock, "vol-0a", reach).unwrap();
    let second = ShardRecord {
        shard: Shard::new(SHARD + 1).unwrap(),
        reach: Reach::Instance,
        ..shard_record(state)
    };
    client.create_shard(second).map(drop)
}

#[test]
fn a_store_opened_on_shared_reach_refuses_a_single_reach_create_and_one_on_single_reach_admits_it()
{
    let shared = state("create-shared");
    let refused = StoreError::Codec(crate::failover::records::CodecError::Version);
    assert_eq!(
        second_single_reach_create(&shared, Reach::Shared),
        Err(refused)
    );
    assert_eq!(shard_record(&shared).reach, Reach::Shared);
    let second = shared.join(STORE_DIR).join(format!("shard-{}", SHARD + 1));
    assert!(!second.exists(), "the refused create writes no record");
    remove(&shared);

    let single = state("create-single");
    assert_eq!(second_single_reach_create(&single, Reach::Instance), Ok(()));
    assert_eq!(shard_record(&single).reach, Reach::Instance);
    remove(&single);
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
    // The reload and both raises write the open file in place: the bump raises a mark the table holds, and the
    // shard create brings one new mark, which finds a free slot.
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
        (held["watermark"].0, marks(&held["watermark"].2)),
        (
            mark.metadata().unwrap().ino(),
            [Some((4, (1, 3))), Some((1, (1, 3)))]
        ),
        "the watermark is the file that stood before the run, raised to the run's bump and the created shard"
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
    let unmarked = Watermark::default().encode();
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
    assert!(
        refused.starts_with("soak store: the state directory must be")
            && refused.ends_with("the opened directory differs"),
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

/// `store_dir` creates and syncs through the state directory it opened: behind that open and its check, a
/// private directory takes the state directory's name, and the store directory appears in the directory that was
/// opened while the directory under the name is neither opened nor changed.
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
                    refused.ends_with("is not a private directory of this user"),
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

/// A failed directory sync behind a publication refuses the first run and rolls nothing back: the rename already
/// ran, so the published entry stands in the store directory with its durability unconfirmed. The second
/// directory sync of a first run follows the watermark's publication, the third its reload and the fourth the
/// first page's publication.
#[test]
fn a_failed_sync_behind_a_publication_refuses_and_leaves_the_published_entry() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};
    let eio = "Input/output error (os error 5)";
    let renamed = (RecordStep::Rename, None);
    let synced = (RecordStep::DirectorySync, Some(Scripted::Pass));
    for (passed, ahead, published, refusal) in [
        (
            1,
            renamed,
            vec!["watermark"],
            format!("soak watermark: {eio}"),
        ),
        (
            2,
            synced,
            vec!["watermark"],
            format!("soak watermark: {eio}"),
        ),
        (
            3,
            renamed,
            vec!["page-1-0", "watermark"],
            "soak store: Unknown".to_owned(),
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
        assert_eq!(
            script.reached.last_chunk::<3>(),
            Some(&[ahead, (RecordStep::DirectoryOpen, None), faulted]),
            "{passed}: the faulted sync is the run's last step: a publication's follows its rename, the reload's the publication's passed sync"
        );
        assert_eq!(refused, Err(refusal), "{passed}");
        let standing = entries(&state.join(STORE_DIR));
        assert_eq!(
            standing.keys().map(|name| &**name).collect::<Vec<_>>(),
            published,
            "{passed}: the published entries stand and no later record is written"
        );
        drop(lock);
        remove(&state);
    }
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

const MOUNT_DEADLINE: Duration = Duration::from_secs(60);
/// Both forked copies of the mount case share one cutoff: `MOUNT_DEADLINE - MOUNT_STOP` from the start of the
/// child's body.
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
    match store_dir(lock) {
        Ok(_) => Err(admitted),
        Err(refusal) if refusal.ends_with("stands on another mount than the state directory") => {
            Ok(())
        }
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
            let skips = [
                skipped("the copy with mounts at the store's path", other),
                skipped("the copy behind a bind of the state directory", behind),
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

fn staged(path: &Path, bytes: &[u8]) {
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
    assert_eq!((kept, swept), (Vec::<String>::new(), Vec::new()));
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
    let first = Item {
        version: Version::FIRST,
        value: b"the record".to_vec(),
    };
    let later = Item {
        version: Version::FIRST.next().unwrap(),
        value: b"the record".to_vec(),
    };
    let trailing = [slot(0, &first), b"trailing".to_vec()].concat();
    let mut both = slot(0, &first);
    both.resize(usize::try_from(SECOND).unwrap(), 0);
    both.extend(slot(SECOND, &later));
    let rows: [(&str, Vec<u8>, String); 3] = [
        (
            "shard-1.tmp",
            trailing,
            "bytes its record's proof refuses".to_owned(),
        ),
        (
            "replacement-1.tmp",
            slot(0, &later),
            "bytes its record's proof refuses".to_owned(),
        ),
        (
            "standbys-1.tmp",
            both.clone(),
            format!("{} bytes, past its record's bound", both.len()),
        ),
    ];
    for (name, bytes, _) in &rows {
        staged(&state.join("soak-store").join(name), bytes);
    }
    let (dir, owner) = store_dir(&lock).unwrap();
    let kept = LocalStore::over(dir, owner).unwrap().swept();
    let mut kept: Vec<String> = kept.iter().map(ToString::to_string).collect();
    kept.sort();
    let left: Vec<Vec<u8>> = rows
        .iter()
        .map(|(name, ..)| fs::read(state.join("soak-store").join(name)).unwrap())
        .collect();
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
    let rows = [
        ("shard-1.tmp", first(shard(2)), true),
        ("volume-vol-0a.tmp", first(shard(1)), true),
        ("shard-3.tmp", first(shard(3)), false),
    ];
    for (name, bytes, _) in &rows {
        staged(&state.join("soak-store").join(name), bytes);
    }
    let (dir, owner) = store_dir(&lock).unwrap();
    let kept = LocalStore::over(dir, owner).unwrap().swept();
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
    let kept = fs::read(&staging).unwrap();
    fs::remove_file(&staging).unwrap();
    let mut loaded = Vec::new();
    for whole in [Watermark::default().encode(), Vec::new()] {
        staged(&staging, &whole);
        let mut log = HeldLog::in_dir(&dir).unwrap();
        let removed = !staging.exists();
        log.record(&Watermark::default()).unwrap();
        loaded.push((removed, log.load().unwrap() == Watermark::default()));
    }
    drop(lock);
    remove(&state);
    let named = "kept the staging entry \"watermark.tmp\": bytes its record's proof refuses";
    assert_eq!(refused.as_deref(), Some(named));
    assert_eq!(kept, b"a cut watermark");
    assert_eq!(
        loaded,
        [(true, true), (true, true)],
        "(removed, the next record loads)"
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
    assert_eq!(
        (read_opened, write_opened),
        (false, false),
        "(the read, the write) opened the FIFO"
    );
    assert_eq!(read, Some(true), "the read refuses the FIFO");
    assert_eq!(written, Some(Outcome::NotCommitted(Refusal::Unsent)));
}
