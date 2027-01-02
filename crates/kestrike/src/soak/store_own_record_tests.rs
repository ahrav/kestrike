//! The soak store preserves the watermark byte for byte when it rejects a higher-version shard record for a
//! volume, owner, or reach mismatch. Restoring only the original shard record lets `volume_session` open the
//! next session.

use std::fs;

use super::tests::{Held, remove, rewrite_shard, staged, state};
use super::*;
use crate::bind::record_step::{RecordStep, Scripted, scripted_run};
use crate::failover::records::Record;
use crate::storage::store::Tracked;

fn key() -> Key {
    Key::Shard(Shard::new(SHARD).unwrap())
}

fn ran_once(name: &str) -> (std::path::PathBuf, Held) {
    let state = state(name);
    let mut lock = Held::acquire(&state).unwrap();
    volume_session(&mut lock, "vol-0a").unwrap();
    (state, lock)
}

/// `volume_session` reports the specific mismatch and preserves the watermark byte for byte. Restoring only
/// the original shard record lets the next session open at epoch 4.
#[test]
fn a_record_of_another_volume_owner_or_reach_above_the_mark_keeps_the_watermark() {
    type Other = fn(ShardRecord) -> ShardRecord;
    let rows: [(&str, Other, String); 3] = [
        (
            "volume",
            |record| ShardRecord {
                active: VolumeId::new("vol-0b").unwrap(),
                ..record
            },
            format!("soak store: shard 1 names vol-0b, not vol-0a; {RESTORE}"),
        ),
        (
            "owner",
            |record| ShardRecord {
                owner: Host::new(2).unwrap(),
                ..record
            },
            format!("soak store: shard 1 names host 2 as owner, not host 1; {RESTORE}"),
        ),
        (
            "reach",
            |record| ShardRecord {
                reach: Reach::Instance,
                ..record
            },
            format!(
                "soak store: shard 1 states Instance reach over a device of Shared reach, \
                 SingleReachCheck::Reach reach=Instance; {FORMAT}"
            ),
        ),
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (name, other, refusal) in rows {
        let (state, mut lock) = ran_once(&format!("own-record-{name}"));
        let shard = state.join("soak-store/shard-1");
        let watermark = state.join("soak-store/watermark");
        let (right, mark) = (fs::read(&shard).unwrap(), fs::read(&watermark).unwrap());
        rewrite_shard(&lock, |value| {
            other(ShardRecord::decode(value).unwrap())
                .encoded(&key())
                .unwrap()
        });
        let refused = volume_session(&mut lock, "vol-0a").unwrap_err();
        let kept = fs::read(&watermark).unwrap() == mark;
        fs::write(&shard, &right).unwrap();
        let next = volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get());
        drop(lock);
        remove(&state);
        seen.push((name, refused, kept, next));
        expected.push((name, refusal, true, Ok(4)));
    }
    assert_eq!(
        seen, expected,
        "a record of another volume, owner and reach at a higher version: the run's refusal, whether the \
         watermark's file kept every byte behind it, and the session epoch of the run over the first run's \
         record put back alone"
    );
}

/// When the shard record names another volume and its version falls below the watermark, `volume_session`
/// reports the regression.
#[test]
fn a_record_of_another_volume_below_the_mark_reports_the_regression() {
    let (state, mut lock) = ran_once("own-record-regressed");
    let shard = state.join("soak-store/shard-1");
    let watermark = state.join("soak-store/watermark");
    let right = fs::read(&shard).unwrap();
    rewrite_shard(&lock, |value| {
        let record = ShardRecord {
            active: VolumeId::new("vol-0b").unwrap(),
            ..ShardRecord::decode(value).unwrap()
        };
        record.encoded(&key()).unwrap()
    });
    let foreign = fs::read(&shard).unwrap();
    fs::write(&shard, &right).unwrap();
    let later: Vec<u32> = (0..2)
        .map(|_| volume_session(&mut lock, "vol-0a").unwrap().epoch().get())
        .collect();
    let mark = fs::read(&watermark).unwrap();
    fs::write(&shard, &foreign).unwrap();
    let refused = volume_session(&mut lock, "vol-0a").unwrap_err();
    let kept = fs::read(&watermark).unwrap() == mark;
    drop(lock);
    remove(&state);
    assert_eq!(
        later,
        [4, 6],
        "control: two runs raised the mark past the other volume's record"
    );
    assert_eq!(
        (refused, kept),
        (
            format!(
                "soak store: shard 1 fell below or reused the mark its watermark holds \
                 (Regression(Value(Shard(Shard(1))))); {RESTORE}"
            ),
            true
        ),
        "the refusal of a record of another volume below the mark, and whether the watermark kept every byte"
    );
}

fn planted_at_rename(
    nth: usize,
    path: std::path::PathBuf,
    bytes: Vec<u8>,
) -> impl FnMut(RecordStep) {
    let mut renames = 0;
    move |step| {
        if step == RecordStep::Rename {
            renames += 1;
            if renames == nth {
                staged(&path, &bytes);
            }
        }
    }
}

#[test]
fn an_entry_that_takes_a_record_s_name_ahead_of_the_create_s_rename_stands_and_the_create_is_refused()
 {
    let item = |value: &[u8]| Item {
        version: Version::FIRST,
        value: value.to_vec(),
    };
    let other = slot(0, &item(b"other"));
    let mut seen = Vec::new();
    for taken in [true, false] {
        let state = state(&format!("create-taken-{taken}"));
        let record = state.join("shard-1");
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let nth = if taken { 1 } else { usize::MAX };
        let observe = planted_at_rename(nth, record.clone(), other.clone());
        let write = Write::Create(b"one".to_vec());
        let (created, _) = scripted_run(&[], observe, || store.write(&key(), &write));
        let stands = fs::read(&record).unwrap() == other;
        let staged = state.join("shard-1.tmp").exists();
        let read = store.read(&key());
        drop(store);
        remove(&state);
        seen.push((taken, created, stands, staged, read));
    }
    assert_eq!(
        seen,
        [
            (
                true,
                Outcome::NotCommitted(Refusal::Condition),
                true,
                false,
                Ok(Some(item(b"other")))
            ),
            (
                false,
                Outcome::Committed(Version::FIRST),
                false,
                false,
                Ok(Some(item(b"one")))
            ),
        ],
        "a create whose record name another entry takes ahead of the rename, and one whose name stays free: \
         the create, whether the name holds the other entry's bytes, whether the staging file stands, and \
         a read of the key"
    );
}

#[test]
fn a_watermark_that_appears_ahead_of_the_seed_stands_and_the_next_run_reads_it() {
    let (donor, mut donor_lock) = ran_once("seed-donor");
    volume_session(&mut donor_lock, "vol-0a").unwrap();
    let marked = fs::read(donor.join("soak-store/watermark")).unwrap();
    drop(donor_lock);
    remove(&donor);
    let state = state("seed-taken");
    let mut lock = Held::acquire(&state).unwrap();
    let store = state.join("soak-store");
    let observe = planted_at_rename(1, store.join("watermark"), marked.clone());
    let (first, _) = scripted_run(&[], observe, || {
        volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get())
    });
    let stands = fs::read(store.join("watermark")).unwrap() == marked;
    let left = names(&store);
    let next = volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get());
    drop(lock);
    remove(&state);
    assert_eq!(
        (first, stands, left, next),
        (
            Err(
                "soak watermark: the record's name is taken, and the entry under it stands as it stood"
                    .to_owned()
            ),
            true,
            vec!["watermark".to_owned()],
            Err(format!(
                "soak store: shard 1 is absent while the watermark holds its mark; {RESTORE}"
            )),
        ),
        "a first run whose watermark name a marked watermark takes ahead of the seed's rename: the run, \
         whether the name holds the marked watermark's bytes, the store directory's entries, and the next run"
    );
}

#[test]
fn a_label_that_appears_ahead_of_its_create_stands_and_the_next_run_reads_it() {
    let state = state("label-taken");
    let lock = Held::acquire(&state).unwrap();
    let store = state.join("soak-store");
    let committed = format!("kestrike-soak-label 1\ncommitted {}\n", "5a".repeat(16));
    let volume = VolumeId::new("vol-0a").unwrap();
    let run = |lock: &Held| {
        let (dir, owner) = store_dir(lock).unwrap();
        open_typed(dir, owner, &volume, (Reach::Shared, true))
            .map_err(Unopened::text)
            .and_then(super::super::store::Prepared::activate)
            .map(|opened| opened.session.epoch().get())
    };
    let observe = planted_at_rename(2, store.join("label"), committed.clone().into_bytes());
    let (first, _) = scripted_run(&[], observe, || run(&lock));
    let stands = fs::read_to_string(store.join("label")).unwrap() == committed;
    let left = names(&store);
    let next = run(&lock);
    drop(lock);
    remove(&state);
    assert_eq!(
        (first, stands, left, next),
        (
            Err(
                "soak store: the label record: the record's name is taken, and the entry under it stands \
                 as it stood"
                    .to_owned()
            ),
            true,
            vec!["label".to_owned(), "watermark".to_owned()],
            Err(format!(
                "soak store: the label record names a format while shard 1 is absent; {RESTORE}"
            )),
        ),
        "a first run whose label name a committed label takes ahead of the create's rename: the run, whether \
         the name holds the committed label's bytes, the store directory's entries, and the next run"
    );
}

#[test]
fn a_store_directory_that_refuses_the_create_s_rename_is_named_and_holds_no_record() {
    use super::super::bound::COMPLAINED;
    let pass = (RecordStep::Rename, Scripted::Pass);
    let refuse = (RecordStep::Rename, Scripted::Errno(libc::EINVAL));
    let rows: [(&str, &[(RecordStep, Scripted)]); 2] =
        [("seed", &[refuse]), ("record", &[pass, refuse])];
    for (name, outcomes) in rows {
        let state = state(&format!("create-unflagged-{name}"));
        let mut lock = Held::acquire(&state).unwrap();
        let store = state.join("soak-store");
        COMPLAINED.set(Some(Vec::new()));
        let (first, _) = scripted_run(
            outcomes,
            |_| {},
            || volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get()),
        );
        let complained = COMPLAINED.take().unwrap();
        let left = names(&store);
        let next = volume_session(&mut lock, "vol-0a").map(|session| session.epoch().get());
        drop(lock);
        remove(&state);
        let first = first.unwrap_err();
        let named = |line: &str, start: &str| {
            line.starts_with(start)
                && line.contains(store.to_str().unwrap())
                && line.contains("RENAME_NOREPLACE")
        };
        match name {
            "seed" => {
                assert!(
                    named(&first, "soak watermark: the store directory "),
                    "{first}"
                );
                assert_eq!((complained, left), (Vec::new(), Vec::new()), "{name}");
            }
            _ => {
                assert!(named(&first, "soak store: Unknown: "), "{first}");
                let [line] = &complained[..] else {
                    panic!("{name}: one line is said: {complained:?}");
                };
                assert!(
                    named(line, "kestrike-soak: soak store: the store directory "),
                    "{line}"
                );
                assert_eq!(left, ["watermark"], "{name}");
            }
        }
        assert_eq!(
            next,
            Ok(2),
            "{name}: the run behind it, with the rename taken"
        );
    }
}

#[test]
fn a_start_over_a_full_file_system_names_the_file_and_the_cause_at_each_of_its_writes() {
    use crate::bind::DeviceKind;
    use crate::bind::record_step::{SCRIPT, Script};
    use crate::soak::bound_tests::binding;
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let shared = binding(DeviceKind::Ebs, 0x8061, "vol0a");
    let single = binding(DeviceKind::Nvme, 0xcd01, "AWS1F2E3D4C5B6A7980");
    let watermark = "soak watermark: ";
    let label = "soak store: the label record: ";
    let page = "soak store: Unknown: STORE/page-1-0: ";
    let shard = "soak store: Unknown: STORE/shard-1: ";
    let renewed = "soak store: Unavailable: STORE/shard-1: ";
    let marked = "soak store: Log: STORE/watermark: ";
    let fresh = [watermark, label, watermark, page, shard];
    let rows: [(&NvmeBinding, bool, &[&str], usize); 4] = [
        (&shared, false, &fresh, 2),
        (&shared, true, &[watermark, renewed], 1),
        (&single, false, &[watermark, watermark, page, shard], 2),
        (&single, true, &[watermark, renewed], 1),
    ];
    for (nvme, ran, writes, marks) in rows {
        for step in [RecordStep::Create, RecordStep::Write, RecordStep::FileSync] {
            let mut writes = writes.to_vec();
            if step == RecordStep::FileSync {
                // The reload syncs the watermark that it read ahead of the copy's own sync.
                let copied = writes.iter().rposition(|named| *named == watermark);
                writes.insert(copied.unwrap(), watermark);
            }
            if step != RecordStep::Create {
                writes.extend([marked].repeat(marks));
            }
            for ahead in 0..=writes.len() {
                let state = state("full-start");
                let store = state.join(STORE_DIR).display().to_string();
                let mut lock = Held::acquire(&state).unwrap();
                if ran {
                    open(&mut lock, nvme)
                        .map(drop)
                        .expect("premise: a first run");
                }
                let mut outcomes = vec![(step, Scripted::Pass); ahead];
                outcomes.push((step, Scripted::Errno(libc::ENOSPC)));
                SCRIPT.set(Some(Script {
                    outcomes,
                    reached: Vec::new(),
                    observe: Box::new(|_| {}),
                }));
                let opened = open(&mut lock, nvme).map(drop);
                let refused = SCRIPT.take().unwrap().outcomes.is_empty();
                drop(lock);
                remove(&state);
                let expected = match writes.get(ahead) {
                    Some(named) => Err(format!(
                        "{}No space left on device (os error 28)",
                        named.replace("STORE", &store)
                    )),
                    None => Ok(()),
                };
                assert_eq!(
                    (opened, refused),
                    (expected, ahead < writes.len()),
                    "kind {}, ran before: {ran}, {step:?} {ahead}",
                    nvme.kind
                );
            }
        }
    }
}

#[test]
fn a_mark_the_watermark_refused_behind_the_bump_names_the_watermark_and_the_cause() {
    let (state, mut lock) = ran_once("mark-refused");
    let store = state.join(STORE_DIR);
    let watermark = store.join("watermark");
    let (log, second) = (watermark.clone(), store.join("second"));
    LOADED.set(Some(Box::new(move || fs::hard_link(log, second).unwrap())));
    let refused = volume_session(&mut lock, "vol-0a").map(drop);
    drop(lock);
    remove(&state);
    assert_eq!(
        refused,
        Err(format!(
            "soak store: Log: {}: the watermark file has more than one hard link",
            watermark.display()
        ))
    );
}

#[test]
fn a_refusal_with_no_system_error_names_no_cause_of_an_earlier_call() {
    let (state, lock) = ran_once("cause-of-one-call");
    let (dir, owner) = store_dir(&lock).unwrap();
    let mut store = LocalStore::over(dir, owner).unwrap();
    let held = store.read(&key()).unwrap().unwrap();
    UNWRITABLE.set(Some(libc::EIO));
    let read = store.read(&key()).map(drop);
    UNWRITABLE.set(None);
    let unavailable = store.failed.worded(StoreError::Unavailable);
    let stale = Write::Exact {
        expect: Version::FIRST,
        value: held.value,
    };
    let written = store.write(&key(), &stale);
    let refused = store.failed.worded(StoreError::Refused(Refusal::Condition));
    let shard = state.join(STORE_DIR).join("shard-1");
    drop((store, lock));
    remove(&state);
    assert_eq!(
        (read, written),
        (Err(Unavailable), Outcome::NotCommitted(Refusal::Condition)),
        "premise: a read that failed, then a write over another version"
    );
    assert_eq!(
        (unavailable, refused),
        (
            format!(
                "soak store: Unavailable: {}: Input/output error (os error 5)",
                shard.display()
            ),
            "soak store: Refused(Condition)".to_owned()
        )
    );
}

fn names(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn owner() -> u32 {
    use std::os::unix::fs::MetadataExt;
    fs::metadata("/proc/self").unwrap().uid()
}
