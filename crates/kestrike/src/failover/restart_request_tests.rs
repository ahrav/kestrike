use crate::failover::records::{Namespace, Record, ShardRecord, VolumeRecord};
use crate::failover::restart::tests::{Card, restart, sample, store, volume_record};
use crate::failover::takeover::tests as takeover_tests;
use crate::storage::store::sim::{MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Read, Store, Unavailable, Version, Write};
use std::cell::Cell;
use std::rc::Rc;

fn rendered(request: &Request) -> String {
    let key = |key: &Key| match key {
        Key::Shard(_) => "shard".to_owned(),
        Key::Volume(_) => "volume".to_owned(),
        Key::Page(_, page) => format!("page {page}"),
        Key::Standbys(_) => "standbys".to_owned(),
        Key::Replacement(_) => "replacement".to_owned(),
    };
    match request {
        Request::Read(at) => format!("read {}", key(at)),
        Request::Write(at, Write::Create(_)) => format!("create {}", key(at)),
        Request::Write(at, Write::Exact { value, .. }) => {
            let tenure = ShardRecord::decode(value).map(|record| {
                format!(
                    " E={} named={}",
                    record.attempts,
                    record.checkpoint.is_some()
                )
            });
            format!("write {}{}", key(at), tenure.unwrap_or_default())
        }
        Request::Device(name) => format!("device {name}"),
    }
}

#[derive(Clone)]
struct Moving {
    inner: Recorder,
    store: Shared,
    written: Rc<Cell<bool>>,
    moved: Rc<Cell<bool>>,
}

impl Store for Moving {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let read = self.inner.read(key);
        if matches!(key, Key::Shard(_)) && self.written.get() && !self.moved.replace(true) {
            takeover_tests::rewrite(&self.store, |held| held);
        }
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let outcome = self.inner.write(key, write);
        if matches!(key, Key::Shard(_)) {
            self.written.set(true);
        }
        outcome
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

struct Traced {
    requests: Vec<String>,
    read: Read<ShardRecord>,
    moved: bool,
}

fn traced(
    store: &Shared,
    run: impl FnOnce(&mut Client<Moving, MemLog>) -> Read<ShardRecord>,
) -> Traced {
    let recorder = Recorder::new(store);
    let moving = Moving {
        inner: recorder.clone(),
        store: store.clone(),
        written: Rc::default(),
        moved: Rc::default(),
    };
    let mut client = Client::open(moving.clone(), MemLog::default()).unwrap();
    let read = run(&mut client);
    Traced {
        requests: recorder.take().iter().map(rendered).collect(),
        read,
        moved: moving.moved.get(),
    }
}

fn stored_now(store: &Shared, read: &Read<ShardRecord>) -> (Version, ShardRecord) {
    let item = (store.0.borrow())
        .current(&Key::Shard(read.value().shard))
        .cloned()
        .unwrap();
    (item.version, ShardRecord::decode(&item.value).unwrap())
}

fn warm_store(volume: VolumeRecord) -> Shared {
    store(takeover_tests::shard_record(), volume)
}

#[test]
fn a_shared_restart_and_takeover_issue_the_store_requests_of_the_base_and_return_their_committed_read()
 {
    let store = warm_store(volume_record());
    let restarted = traced(&store, |client| {
        let restarted = restart()
            .run(client, &sample(), &mut Card::new())
            .expect("the restart");
        restarted.read().clone()
    });
    assert_eq!(
        restarted.requests,
        [
            "read volume",
            "read shard",
            "read volume",
            "write shard E=5 named=true",
            "read volume",
            "read page 0",
            "read page 1",
            "write page 0",
            "write page 1",
            "read page 2",
        ],
        "the restart"
    );
    assert!(
        !restarted.moved,
        "the restart reads the shard record once, ahead of its bump"
    );
    let read = restarted.read;
    assert_eq!(
        (read.version(), *read.value()),
        stored_now(&store, &read),
        "the restart returns the record its bump committed, at the version it committed"
    );
    assert!(read.value().checkpoint.is_some() && read.value().attempts == 5);

    let store = warm_store(takeover_tests::with_c());
    takeover_tests::fence_owner(&store);
    let taken = traced(&store, |client| {
        let reservation = takeover_tests::a_holds_c_registered();
        let mut card = takeover_tests::Card::new(takeover_tests::c_pair(), &reservation);
        let taken = takeover_tests::takeover_of(&store, takeover_tests::c_host())
            .run(client, &takeover_tests::stored_c(), &mut card)
            .expect("the takeover");
        taken.read().clone()
    });
    assert_eq!(
        taken.requests,
        [
            "read shard",
            "read volume",
            "write shard E=5 named=true",
            "read volume",
            "read shard",
            "read volume",
            "read shard",
            "read page 0",
            "read page 1",
            "write page 0",
            "write page 1",
            "read page 2",
        ],
        "the takeover"
    );
    assert!(
        taken.moved,
        "a writer moved the record between the takeover's two tenure checks"
    );
    let read = taken.read;
    assert_eq!(
        (read.version(), *read.value()),
        stored_now(&store, &read),
        "the takeover returns the read of its last tenure check, at that check's version"
    );
}
