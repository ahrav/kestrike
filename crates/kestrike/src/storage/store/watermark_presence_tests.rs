//! The checkpoint presence a store client keeps in its watermark log's file: an observation that changes the
//! presence of a mark is a raise under one data sync, an identical reread writes nothing, a failed sync withdraws
//! the client, and a client that reopens on the file compares what its predecessor last observed.

use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::sim::Shared;
use super::watermark::{Watermark, in_format_2};
use super::{Alarm, Client, FileLog, Key, Regression, StoreError, Version, WatermarkLog};
use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};
use crate::failover::records::{Ancestry, Host, NamedCheckpoint, ShardRecord, Suffix};
use crate::storage::store_tests::{record, seeded, shard, stored};

/// A checkpoint of the session at generation 3 and `E = 1`.
const NAMED: NamedCheckpoint = NamedCheckpoint {
    slot: 1,
    session: (3 << 32) | 2,
    capture: 1,
    units: 4,
};
/// The bytes of the log's header and of each of its slots, and a slot's byte that holds the presence's tag.
const WIDE: usize = 128;
const TAG: usize = 52;

fn key() -> Key {
    Key::Shard(shard())
}

/// The shard record at `attempts` that names `NAMED`.
fn named(attempts: u32) -> ShardRecord {
    let suffix = Suffix {
        session: NAMED.session,
        start: 5,
        certified: 6,
        end: 7,
    };
    ShardRecord {
        attempts,
        checkpoint: Some(NAMED),
        cut: 5,
        ancestry: Ancestry::new(&[suffix]).unwrap(),
        standby: Some(Host::new(77).unwrap()),
        ..record()
    }
}

/// The shard record at `attempts` that names no checkpoint.
fn unnamed(attempts: u32) -> ShardRecord {
    ShardRecord {
        attempts,
        standby: Some(Host::new(77).unwrap()),
        ..record()
    }
}

/// Commits `value` as the record's next version, as another writer does.
fn put(store: &Shared, value: ShardRecord) -> Version {
    crate::failover::takeover::tests::rewrite(store, |_| value);
    stored(store).0
}

/// A log file at `path` that holds the stored record's mark and no presence, as the reload of a format 2 file
/// leaves it.
fn unobserved(store: &Shared, path: &Path) -> Watermark {
    let (version, held) = stored(store);
    let mut mark = Watermark::default();
    let at = (version, (held.generation.get(), held.attempts));
    assert_eq!(mark.observe(key(), at), Ok(true));
    FileLog::new(path.to_owned())
        .unwrap()
        .record(&mark)
        .unwrap();
    mark
}

fn opened(store: &Shared, path: &Path) -> Client<Shared, FileLog> {
    Client::open(store.clone(), FileLog::new(path.to_owned()).unwrap()).unwrap()
}

/// `call`'s result and the record steps it reached, each with the outcome `outcomes` scripted for it.
fn stepped<T>(
    outcomes: Vec<(RecordStep, Scripted)>,
    call: impl FnOnce() -> T,
) -> (T, Vec<(RecordStep, Option<Scripted>)>) {
    SCRIPT.set(Some(Script {
        outcomes,
        reached: Vec::new(),
        observe: Box::new(|_| ()),
    }));
    let result = call();
    let script = SCRIPT.take().expect("the script stands behind the call");
    (result, script.reached)
}

/// The slots of the log file at `path`, the header among them as the first, that differ between `before` and the
/// file now.
fn changed(path: &Path, before: &[u8]) -> Vec<usize> {
    let after = std::fs::read(path).unwrap();
    assert_eq!(after.len(), before.len(), "the file's length");
    let slots = before.chunks(WIDE).zip(after.chunks(WIDE)).enumerate();
    let differs = slots.filter(|(_, (before, after))| before != after);
    differs.map(|(index, _)| index).collect()
}

/// A client's first observation of a mark at an unchanged version counts as a raise: the read writes the mark's
/// slot in place, with the presence in it, under one data sync and no whole record, before it returns, and the
/// file then loads the watermark the client holds. A read that repeats the version, the value and the presence
/// reaches no step of the log and leaves the file's bytes.
#[test]
fn an_observation_that_changes_the_presence_is_written_under_one_data_sync_and_an_identical_reread_writes_nothing()
 {
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-presence", 0o700);
    let path = directory.join("mark");
    let store = seeded();
    let version = put(&store, named(1));
    let bare = unobserved(&store, &path);
    let mut client = opened(&store, &path);
    assert_eq!(*client.watermark(), bare, "the opened client's watermark");
    let file = std::fs::metadata(&path).unwrap().ino();
    let before = std::fs::read(&path).unwrap();

    let (read, reached) = stepped(Vec::new(), || client.read::<ShardRecord>(key()));
    let read = read.map(|read| (read.version(), *read.value()));
    assert_eq!(read, Ok((version, named(1))), "the read");
    assert_eq!(
        reached,
        [(RecordStep::Write, None), (RecordStep::FileSync, None)],
        "the log's steps: one write call, then one data sync"
    );
    assert_eq!(changed(&path, &before), [1], "the mark's slot alone");
    let after = std::fs::read(&path).unwrap();
    let tags = (before[WIDE + TAG], after[WIDE + TAG]);
    assert_eq!(tags, (0, 2), "the slot's tag: not observed, then named");
    let in_place = std::fs::metadata(&path).unwrap().ino() == file;
    assert!(in_place, "the raise wrote the file the client opened");
    let loaded = FileLog::new(path.clone()).unwrap().load().unwrap();
    assert_eq!(&loaded, client.watermark(), "the file's watermark");
    assert_ne!(loaded, bare, "the presence is part of the watermark");

    let (again, reached) = stepped(Vec::new(), || client.read::<ShardRecord>(key()));
    assert_eq!(again.map(|read| read.version()), Ok(version), "the reread");
    assert_eq!(
        reached,
        [],
        "an identical reread reaches no step of the log"
    );
    assert_eq!(changed(&path, &after), [0usize; 0], "the file's bytes");
    assert_eq!(client.alarm(), Alarm::Clear);
    std::fs::remove_dir_all(&directory).unwrap();
}

/// The raise that a changed presence alone brings withdraws the client where its data sync fails: the read
/// returns `Log`, the alarm reads `Log`, and the next call returns `Withdrawn` with no request to the store. The
/// control is the case above, whose sync passes.
#[test]
fn a_failed_sync_of_a_changed_presence_withdraws_the_client() {
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-unsynced", 0o700);
    let path = directory.join("mark");
    let store = seeded();
    put(&store, named(1));
    unobserved(&store, &path);
    let mut client = opened(&store, &path);
    let failing = vec![(RecordStep::FileSync, Scripted::Errno(libc::EIO))];
    let (read, reached) = stepped(failing, || client.read::<ShardRecord>(key()));
    assert_eq!(read.map(drop), Err(StoreError::Log), "the read");
    let failed = (RecordStep::FileSync, Some(Scripted::Errno(libc::EIO)));
    let written = (RecordStep::Write, None);
    assert_eq!(
        reached,
        [written, failed],
        "the raise reached its data sync"
    );
    assert_eq!((client.alarm(), client.withdrawn()), (Alarm::Log, true));
    let requests = store.0.borrow().requests(&key());
    let next = client.read::<ShardRecord>(key()).map(drop);
    assert_eq!(next, Err(StoreError::Withdrawn), "the next call");
    let unasked = store.0.borrow().requests(&key()) == requests;
    assert!(unasked, "a withdrawn client issues no request");
    std::fs::remove_dir_all(&directory).unwrap();
}

/// What a client that reopens on a log file answers a record with, and its alarm.
type Answer = (Result<(), StoreError>, Alarm);

/// A predecessor reads the record `observed`, another writer commits `later` above it, and a client that opens
/// on the predecessor's log file reads the record. With `kept` the file is the one the predecessor wrote; without
/// it the file holds the predecessor's mark and no presence, as the reload of a format 2 file leaves it.
fn reopened(observed: ShardRecord, later: &[ShardRecord], kept: bool) -> Answer {
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-reopened", 0o700);
    let path = directory.join("mark");
    let store = seeded();
    put(&store, observed);
    unobserved(&store, &path);
    if kept {
        let mut predecessor = opened(&store, &path);
        let read = predecessor.read::<ShardRecord>(key()).unwrap();
        assert_eq!(*read.value(), observed, "the predecessor's read");
        assert_eq!(predecessor.alarm(), Alarm::Clear);
    }
    for record in later {
        put(&store, *record);
    }
    let mut client = opened(&store, &path);
    let read = client.read::<ShardRecord>(key()).map(drop);
    std::fs::remove_dir_all(&directory).unwrap();
    (read, client.alarm())
}

/// A client that reopens on the log file its predecessor wrote refuses what that predecessor would refuse. Behind
/// an observed record that names a checkpoint, a record that names none at the capturing session's `E` is no
/// clear of it; behind an observed record at `E = 2` that names none, a record two versions above it that names a
/// checkpoint of the session at `E = 1` names a capture below the observed record. Each withdraws the reopened
/// client as a `Checkpoint` regression. Over a log file that holds the same mark and no presence the client takes
/// its first observation as given and admits both. The control behind the kept presence is a clear the rule
/// admits: no checkpoint at `E = 2`, two versions above the named record at `E = 1`.
#[test]
fn a_client_reopened_on_its_predecessor_s_log_file_refuses_the_early_clear_and_the_dropped_name() {
    let refused = (
        Err(StoreError::Regression(Regression::Checkpoint(shard()))),
        Alarm::Checkpoint,
    );
    let admitted = (Ok(()), Alarm::Clear);
    let early = [unnamed(1)];
    let dropped = [named(2), named(2)];
    let cleared = [named(2), unnamed(2)];
    // Each case: the record the predecessor observed, the records committed above it, and the reopened
    // client's answer over the predecessor's file and over a file with no presence.
    for (case, observed, later, kept, bare) in [
        ("the early clear", named(1), &early[..], refused, admitted),
        (
            "the dropped name",
            unnamed(2),
            &dropped[..],
            refused,
            admitted,
        ),
        (
            "a clear the rule admits",
            named(1),
            &cleared[..],
            admitted,
            admitted,
        ),
    ] {
        assert_eq!(
            reopened(observed, later, true),
            kept,
            "{case}: the kept presence"
        );
        assert_eq!(
            reopened(observed, later, false),
            bare,
            "{case}: no presence"
        );
    }
}

/// PRESENCE-KEPT over a file at the log's displaced name, by what the client that wrote it refuses. That client
/// observed a record that names no checkpoint at `E = 2`, and the record two versions above it names a capture of
/// the session at `E = 1`. Its file refuses that record. A log with no observation admits it, at the version
/// between the two as well as in format 2, so with the file beside such a log the open refuses and both files
/// stand. The log that observed the version between the two refuses the record by itself, and its open removes the
/// file.
#[test]
fn an_open_keeps_a_displaced_log_that_refuses_a_record_which_the_log_by_itself_admits() {
    use std::io::{ErrorKind, Write};
    use std::os::unix::fs::OpenOptionsExt;

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-measured", 0o700);
    let [path, displaced] = ["mark", "mark.displaced"].map(|name| directory.join(name));
    let store = seeded();
    let observed = || {
        let read = opened(&store, &path).read::<ShardRecord>(key()).unwrap();
        assert_eq!(*read.value(), unnamed(2), "premise: the observed record");
        std::fs::read(&path).unwrap()
    };
    put(&store, unnamed(2));
    let earlier = in_format_2(&unobserved(&store, &path));
    let aside = observed();
    put(&store, unnamed(2));
    unobserved(&store, &path);
    let bare = std::fs::read(&path).unwrap();
    let own = observed();
    put(&store, named(2));
    let lay = |name: &Path, bytes: &[u8]| {
        std::fs::remove_file(name).ok();
        let mut options = std::fs::OpenOptions::new();
        let mut file = (options.write(true).create_new(true).mode(0o600))
            .open(name)
            .unwrap();
        file.write_all(bytes).unwrap();
    };
    let read = || {
        let log = FileLog::new(path.clone()).unwrap();
        let mut client = Client::open(store.clone(), log).map_err(|error| error.kind())?;
        Ok::<_, ErrorKind>(client.read::<ShardRecord>(key()).map(drop))
    };
    let alone = |log: &[u8]| {
        lay(&path, log);
        read()
    };
    let refused = Ok(Err(StoreError::Regression(Regression::Checkpoint(shard()))));
    assert_eq!(alone(&aside), refused, "the displaced file's own client");
    let rows = [
        ("a version later, with no observation", &bare, Ok(Ok(()))),
        ("format 2", &earlier, Ok(Ok(()))),
        ("a version later, with its own", &own, refused),
    ];
    for (case, log, answer) in rows {
        assert_eq!(alone(log), answer, "{case}: the log by itself");
        lay(&path, log);
        lay(&displaced, &aside);
        let beside = read();
        let left = [&path, &displaced].map(|name| std::fs::read(name).ok());
        if answer == refused {
            assert_eq!(beside, refused, "{case}: beside the displaced file");
            assert_eq!(left[1], None, "{case}: the displaced name");
        } else {
            let stood = [Some(log.clone()), Some(aside.clone())];
            assert_eq!(beside, Err(ErrorKind::AlreadyExists), "{case}: the open");
            assert_eq!(left, stood, "{case}: both files");
            std::fs::remove_file(&displaced).unwrap();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// Negative control: a client that compares no presence, the planted one, admits on its predecessor's log file
/// the early clear and the dropped name, so the refusals of the case above are the kept presence's.
#[test]
fn negative_control_a_client_that_compares_no_presence_admits_what_the_kept_presence_refuses() {
    use crate::failover::flip::plant::{BREAK, Break};

    /// The plant stands while this value lives, also where an assertion fails.
    struct Planted;
    impl Drop for Planted {
        fn drop(&mut self) {
            BREAK.with(|cell| cell.set(None));
        }
    }
    BREAK.with(|cell| cell.set(Some(Break::IgnoresPresence)));
    let _planted = Planted;
    let admitted = (Ok(()), Alarm::Clear);
    for (case, observed, later) in [
        ("the early clear", named(1), vec![unnamed(1)]),
        ("the dropped name", unnamed(2), vec![named(2), named(2)]),
    ] {
        assert_eq!(
            reopened(observed, &later, true),
            admitted,
            "{case}: the kept presence refuses it"
        );
    }
}
