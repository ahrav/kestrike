//! If a volume read returns a lower version than the client previously read or committed for that record, the
//! client reports [`Regression::Value`] and withdraws. Each open starts with an empty set of volume marks.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;

use super::volume_memo_tests::{key, put, volume};
use crate::failover::records::{CodecError, ERA, Record, ShardRecord, VolumeId, VolumeRecord};
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{
    Alarm, Client, Item, Key, Outcome, Regression, Store, StoreError, Unavailable, Version,
    Watermark, WatermarkLog, Write,
};
use crate::storage::store_tests::{client, record, seeded, shard, withdrawn};

fn versions(eras: &[u32]) -> Shared {
    let store = seeded();
    for &era in eras {
        put(&store, volume(era).encode());
    }
    store
}

fn read<S: Store, L: WatermarkLog>(host: &mut Client<S, L>) -> Result<u64, StoreError> {
    let read = host.read::<VolumeRecord>(key())?;
    Ok(read.version().get())
}

fn regressed() -> Result<u64, StoreError> {
    Err(StoreError::Regression(Regression::Value(key())))
}

struct Answers {
    inner: Shared,
    reply: Rc<RefCell<Option<Option<Item>>>>,
}

impl Store for Answers {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        match (key, self.reply.take()) {
            (Key::Volume(_), Some(reply)) => Ok(reply),
            (_, reply) => {
                *self.reply.borrow_mut() = reply;
                self.inner.read(key)
            }
        }
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

#[test]
fn a_volume_read_below_a_version_the_client_read_regresses_and_withdraws() {
    for memo in [false, true] {
        let store = versions(&[ERA, ERA + 1]);
        let mut host = client(&store);
        let read = |host: &mut Client<Shared, MemLog>| match memo {
            true => (host.read_volume(record().active)).map(|read| read.version().get()),
            false => read(host),
        };
        assert_eq!(read(&mut host), Ok(2));
        store.schedule(Arm::StaleCurrentRead);
        assert_eq!(read(&mut host), regressed(), "memo {memo}");
        assert_eq!(host.alarm(), Alarm::Regression);
        withdrawn(&mut host);
    }
}

#[test]
fn a_volume_read_below_a_version_the_client_committed_regresses() {
    let store = versions(&[ERA]);
    let mut host = client(&store);
    let first = host.read::<VolumeRecord>(key()).unwrap();
    let written = host.replace(&first, first.value().clone()).unwrap();
    assert_eq!(written.version().get(), 2);
    store.schedule(Arm::StaleCurrentRead);
    assert_eq!(read(&mut host), regressed());
    withdrawn(&mut host);
}

#[test]
fn a_lower_version_with_the_current_bytes_regresses() {
    let store = versions(&[ERA, ERA + 1, ERA + 1]);
    let mut host = client(&store);
    assert_eq!(read(&mut host), Ok(3));
    store.schedule(Arm::StaleCurrentRead);
    assert_eq!(read(&mut host), regressed());
}

#[test]
fn a_first_read_and_a_read_at_the_mark_pass_at_an_earlier_version() {
    let store = versions(&[ERA, ERA + 1, ERA + 2]);
    let log = MemLog::default();
    let mut host = Client::open(store.clone(), log.clone()).unwrap();
    for _ in 0..2 {
        store.schedule(Arm::StaleCurrentRead);
        assert_eq!(read(&mut host), Ok(2));
    }
    assert_eq!(read(&mut host), Ok(3));
    host.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    assert!(log.held() == *host.watermark() && log.held() != MemLog::default().held());
    let mut reopened = Client::open(store.clone(), log).unwrap();
    store.schedule(Arm::StaleCurrentRead);
    assert_eq!(read(&mut reopened), Ok(2));
    assert_eq!(reopened.alarm(), Alarm::Clear);
}

#[test]
fn an_absent_or_undecodable_volume_record_reads_the_same_under_a_mark_and_keeps_the_client_admitted()
 {
    for (marked, absent) in [(true, true), (true, false), (false, true), (false, false)] {
        let inner = versions(&[ERA, ERA + 1]);
        let garbled = Item {
            version: inner.0.borrow().current(&key()).unwrap().version,
            value: vec![0xFF; 8],
        };
        let reply = Rc::new(RefCell::new(None));
        let answers = Answers {
            inner,
            reply: Rc::clone(&reply),
        };
        let mut host = Client::open(answers, MemLog::default()).unwrap();
        if marked {
            assert_eq!(read(&mut host), Ok(2));
        }
        *reply.borrow_mut() = Some((!absent).then_some(garbled));
        let expected = match absent {
            true => Err(StoreError::Absent),
            false => Err(StoreError::Codec(CodecError::Length)),
        };
        assert_eq!(read(&mut host), expected, "marked {marked} absent {absent}");
        assert!(!host.withdrawn(), "marked {marked} absent {absent}");
    }
}

struct Marked(Version);

impl WatermarkLog for Marked {
    fn load(&self) -> io::Result<Watermark> {
        let mut mark = Watermark::default();
        mark.observe_volume(record().active, self.0)
            .expect("a first mark");
        Ok(mark)
    }

    fn record(&mut self, _: &Watermark) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_client_opens_with_no_volume_mark_whatever_watermark_its_log_returns() {
    let store = versions(&[ERA, ERA + 1, ERA + 2]);
    let log = Marked(Version::new(3).unwrap());
    let mut host = Client::open(store.clone(), log).unwrap();
    store.schedule(Arm::StaleCurrentRead);
    assert_eq!(read(&mut host), Ok(2));
    assert_eq!(host.alarm(), Alarm::Clear);
}

#[test]
fn a_volume_commit_acknowledged_at_the_marked_version_regresses() {
    let store = versions(&[ERA]);
    let mut host = client(&store);
    let first = host.read::<VolumeRecord>(key()).unwrap();
    store.schedule(Arm::LostWrite);
    let commits = |store: &Shared| store.0.borrow().commit_count(&key());
    let lost = host.replace(&first, first.value().clone()).unwrap();
    assert_eq!((lost.version().get(), commits(&store)), (2, 1));
    let again = host.replace(&first, first.value().clone());
    assert_eq!(commits(&store), 2, "the store committed the second write");
    assert_eq!(again.map(|read| read.version().get()), regressed());
    assert_eq!(host.alarm(), Alarm::Regression);
    withdrawn(&mut host);

    let store = versions(&[]);
    let mut host = client(&store);
    store.schedule(Arm::LostWrite);
    let lost = host.create(key(), volume(ERA)).unwrap();
    assert_eq!((lost.version(), commits(&store)), (Version::FIRST, 0));
    let again = host.create(key(), volume(ERA));
    assert_eq!(commits(&store), 1, "the store committed the second create");
    assert_eq!(again.map(|read| read.version().get()), regressed());
    withdrawn(&mut host);
}

#[test]
fn each_volume_holds_its_own_mark() {
    let store = versions(&[ERA, ERA + 1, ERA + 2]);
    let other = VolumeId::new("vol-0b").unwrap();
    let beside = VolumeRecord {
        volume: other,
        ..volume(ERA)
    };
    let created =
        (store.0.borrow_mut()).write(&Key::Volume(other), &Write::Create(beside.encode()));
    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    let mut host = client(&store);
    assert_eq!(read(&mut host), Ok(3));
    let lower = host.read::<VolumeRecord>(Key::Volume(other));
    assert_eq!(lower.map(|read| read.version().get()), Ok(1));
    store.schedule(Arm::StaleCurrentRead);
    assert_eq!(read(&mut host), regressed());
    withdrawn(&mut host);
}
