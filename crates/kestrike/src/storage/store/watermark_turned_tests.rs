//! The record a store client keeps behind a turned-down last read (TURN-DOWN-KEPT in `watermark`): a keep writes
//! a second file beside the log's, durably and ahead of its return, the client that opens next over the log
//! holds the kept record, a released record leaves the file at the log's next write, and a file that stands and
//! is no turn-down file of this build's version refuses the open.

use std::cell::Cell;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::rc::Rc;

use sha2::{Digest, Sha256};

use super::sim::{MemLog, Shared};
use super::watermark::Watermark;
use super::{Alarm, Client, FileLog, Key, StoreError, Unloaded, WatermarkLog};
use crate::failover::records::{Host, Record, ShardRecord};
use crate::storage::store_tests::{record, seeded, shard, stored};

fn key() -> Key {
    Key::Shard(shard())
}

/// The shard record at `attempts`, with a standby named.
fn at(attempts: u32) -> ShardRecord {
    ShardRecord {
        attempts,
        standby: Some(Host::new(77).unwrap()),
        ..record()
    }
}

/// Commits `value` as the record's next version, as another writer does.
fn put(store: &Shared, value: ShardRecord) {
    crate::failover::takeover::tests::rewrite(store, |_| value);
}

/// A first log file at `path`, which holds no mark.
fn seed(path: &Path) {
    FileLog::new(path.to_owned())
        .unwrap()
        .record(&Watermark::default())
        .unwrap();
}

fn opened(store: &Shared, path: &Path) -> Client<Shared, FileLog> {
    Client::open(store.clone(), FileLog::new(path.to_owned()).unwrap()).unwrap()
}

/// The bytes of a turn-down file that holds `kept` alone, written out: the magic, the version 1, the record's
/// length, its stored form and the SHA-256 of that form.
fn file_of(kept: &ShardRecord) -> Vec<u8> {
    let stored = kept.encode();
    let mut bytes = b"WTRN\x00\x01".to_vec();
    bytes.extend((stored.len() as u16).to_be_bytes());
    bytes.extend_from_slice(&stored);
    bytes.extend(Sha256::digest(&stored));
    bytes
}

/// A keep is durable in a second file before it returns, and the next client holds the kept record from its
/// open. The file is the log's name with `.turned`, of mode 0600, and holds the record in its own stored form
/// under a seal; the log's own file keeps its marks and its format. A record the client releases stays in the
/// file until the log's next write, a raise here, which removes the file; the client that opens behind that
/// holds no kept record.
///
/// A keep that holds the record in the client's memory alone gives the next client none. A release that
/// removes nothing leaves the record for every later open.
#[test]
fn a_keep_is_durable_in_a_second_file_and_a_released_record_leaves_it_at_the_next_write() {
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-turned", 0o700);
    let (path, turned) = (directory.join("mark"), directory.join("mark.turned"));
    let store = seeded();
    put(&store, at(2));
    seed(&path);
    let mut client = opened(&store, &path);
    let committed = *client.read::<ShardRecord>(key()).unwrap().value();
    assert_eq!(committed, at(2));
    assert_eq!(client.turned_down(shard()), None, "nothing is kept yet");
    assert!(!turned.exists(), "no file ahead of a keep");
    let marks = Watermark::decode(&std::fs::read(&path).unwrap()).unwrap();

    assert_eq!(client.turn_down(&committed, 1), Ok(()));
    assert_eq!(client.alarm(), Alarm::Clear);
    assert_eq!(client.turned_down(shard()), Some(&committed));
    assert_eq!(std::fs::read(&turned).unwrap(), file_of(&committed));
    let mode = std::fs::metadata(&turned).unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o600, "the file is the log's user's alone");
    let log = std::fs::read(&path).unwrap();
    assert_eq!(&log[..6], b"WMRK\x00\x03", "the log's own format stands");
    assert_eq!(Watermark::decode(&log), Ok(marks), "and so do its marks");
    drop(client);

    let mut next = opened(&store, &path);
    assert_eq!(
        next.turned_down(shard()),
        Some(&committed),
        "the next client holds the kept record from its open"
    );
    next.release(shard());
    assert_eq!(next.turned_down(shard()), None);
    assert!(turned.exists(), "a release writes nothing itself");
    put(&store, at(3));
    next.read::<ShardRecord>(key()).unwrap();
    assert!(!turned.exists(), "the log's next write removes the file");
    drop(next);
    assert_eq!(opened(&store, &path).turned_down(shard()), None);
    std::fs::remove_dir_all(&directory).unwrap();
}

/// The durable drop of a kept record removes the record it names and nothing else of the log. The client keeps
/// a record of its shard and one of another shard, and its log holds a mark of the shard record. A drop that
/// names a record of another tenure than the kept one drops nothing and writes nothing: the file is as it was.
/// The drop of the kept record itself is durable before it returns: the file then holds the other shard's record
/// alone, the log's marks stand as they stood, and the client that opens next holds the other shard's record and
/// none of this shard.
///
/// A drop by shard alone removes the record of the other tenure and fails the second assertion. One that clears
/// the file removes the other shard's record, and one that writes the marks anew from an empty watermark loses
/// the mark.
#[test]
fn a_durable_drop_removes_the_record_it_names_and_leaves_the_marks_and_every_other_kept_record() {
    use crate::net::ownership::Shard;
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-dropped", 0o700);
    let (path, turned) = (directory.join("mark"), directory.join("mark.turned"));
    let store = seeded();
    put(&store, at(2));
    seed(&path);
    let mut client = opened(&store, &path);
    client.read::<ShardRecord>(key()).unwrap();
    let other = ShardRecord {
        shard: Shard::new(shard().get() + 1).unwrap(),
        ..at(2)
    };
    assert_eq!(client.turn_down(&at(2), 1), Ok(()));
    assert_eq!(client.turn_down(&other, 1), Ok(()));
    let marks = Watermark::decode(&std::fs::read(&path).unwrap()).unwrap();
    assert_ne!(marks, Watermark::default(), "premise: the log holds a mark");
    let both = std::fs::read(&turned).unwrap();

    assert_eq!(client.release_durably(&at(3), 1), Ok(()));
    assert_eq!(client.turned_down(shard()), Some(&at(2)));
    assert_eq!(std::fs::read(&turned).unwrap(), both, "nothing was written");

    assert_eq!(client.release_durably(&at(2), 1), Ok(()));
    assert_eq!(client.alarm(), Alarm::Clear);
    assert_eq!(client.turned_down(shard()), None);
    assert_eq!(client.turned_down(other.shard), Some(&other));
    assert_eq!(std::fs::read(&turned).unwrap(), file_of(&other));
    let log = std::fs::read(&path).unwrap();
    assert_eq!(Watermark::decode(&log), Ok(marks), "no mark fell");
    drop(client);

    let next = opened(&store, &path);
    assert_eq!(next.turned_down(shard()), None, "the drop is durable");
    assert_eq!(next.turned_down(other.shard), Some(&other));
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A turn-down file that stands and is not one of this build's refuses the open, as a log that does not decode
/// does: `InvalidData` that carries `Unloaded::Decode`. The rows: a format version the build does not know, one
/// byte of the record changed under its seal, one byte of the seal changed, a file cut one byte short, and a
/// head with no record behind it. A file of this user with a mode other than 0600 refuses `InvalidData` as
/// well. The file as the keep wrote it opens, with its record held.
///
/// An open that reads the marks alone passes every row and starts with no kept record. One that skips a file
/// of an unknown version would drop a member that a later version adds to a kept record.
#[test]
fn a_turn_down_file_of_another_version_or_with_a_failed_seal_refuses_the_open() {
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-turned", 0o700);
    let (path, turned) = (directory.join("mark"), directory.join("mark.turned"));
    let store = seeded();
    put(&store, at(2));
    seed(&path);
    let mut client = opened(&store, &path);
    let committed = *client.read::<ShardRecord>(key()).unwrap().value();
    client.turn_down(&committed, 1).unwrap();
    drop(client);
    let kept = std::fs::read(&turned).unwrap();
    assert_eq!(kept, file_of(&committed));
    let open = || Client::open(store.clone(), FileLog::new(path.clone()).unwrap());

    let changed = |at: usize| {
        let mut bytes = kept.clone();
        bytes[at] ^= 1;
        bytes
    };
    let stored = committed.encode().len();
    let rows = [
        ("a version the build does not know", changed(5)),
        ("a byte of the record", changed(6 + 2 + stored / 2)),
        ("a byte of the seal", changed(6 + 2 + stored)),
        ("a file cut short", kept[..kept.len() - 1].to_vec()),
        ("a head alone", kept[..6].to_vec()),
    ];
    for (row, bytes) in rows {
        std::fs::write(&turned, &bytes).unwrap();
        let refused = open().err().expect(row);
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{row}");
        assert_eq!(Unloaded::of(&refused), Some(Unloaded::Decode), "{row}");
    }

    std::fs::write(&turned, &kept).unwrap();
    std::fs::set_permissions(&turned, std::fs::Permissions::from_mode(0o644)).unwrap();
    let refused = open().err().expect("a file that others may read");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData);

    std::fs::set_permissions(&turned, std::fs::Permissions::from_mode(0o600)).unwrap();
    let client = open().expect("the file as the keep wrote it");
    assert_eq!(client.turned_down(shard()), Some(&committed));
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A log whose whole record fails `fails` times and then records.
#[derive(Clone)]
struct Failing {
    inner: MemLog,
    fails: Rc<Cell<usize>>,
    tried: Rc<Cell<usize>>,
}

impl WatermarkLog for Failing {
    fn load(&self) -> io::Result<Watermark> {
        self.inner.load()
    }

    fn record(&mut self, mark: &Watermark) -> io::Result<()> {
        self.tried.set(self.tried.get() + 1);
        match self.fails.get().checked_sub(1) {
            Some(left) => {
                self.fails.set(left);
                Err(io::ErrorKind::Other.into())
            }
            None => self.inner.record(mark),
        }
    }
}

/// A keep tries the log's record again up to its bound. Under a bound of four tries, a log that fails three
/// records keeps the record at the fourth, and the client stays admitted; a log that fails four keeps nothing:
/// the keep returns `Log`, the client is withdrawn with the alarm at `Log`, and the client that opens next over
/// the log holds no kept record.
///
/// A keep that tries once fails the first row. One that reports a failed keep as kept fails the second.
#[test]
fn a_keep_is_tried_to_its_bound_and_a_log_that_never_records_leaves_the_client_withdrawn() {
    for (fails, kept) in [(3, true), (4, false)] {
        let store = seeded();
        put(&store, at(2));
        let log = Failing {
            inner: MemLog::default(),
            fails: Rc::default(),
            tried: Rc::default(),
        };
        let mut client = Client::open(store.clone(), log.clone()).unwrap();
        let committed = *client.read::<ShardRecord>(key()).unwrap().value();
        assert_eq!(stored(&store).1, committed);
        let before = log.tried.get();
        log.fails.set(fails);
        let result = client.turn_down(&committed, 4);
        assert_eq!(log.tried.get() - before, 4, "{fails} failed records");
        let next = Client::open(store.clone(), log.inner.clone()).unwrap();
        match kept {
            true => {
                assert_eq!(result, Ok(()));
                assert_eq!(client.alarm(), Alarm::Clear);
                assert_eq!(next.turned_down(shard()), Some(&committed));
            }
            false => {
                assert_eq!(result, Err(StoreError::Log));
                assert!(client.withdrawn());
                assert_eq!(client.alarm(), Alarm::Log);
                assert_eq!(next.turned_down(shard()), None);
            }
        }
    }
}
