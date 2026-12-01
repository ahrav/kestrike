use crate::failover::records::{Record, ShardRecord, VolumeRecord};
use crate::failover::restart::tests::{Card, restart, sample, store, volume_record};
use crate::failover::takeover::tests as takeover_tests;
use crate::storage::store::sim::{MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Key, Write};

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

fn traced(
    store: &Shared,
    run: impl FnOnce(&mut Client<Recorder, MemLog>) -> ShardRecord,
) -> (Vec<String>, ShardRecord) {
    let recorder = Recorder::new(store);
    let mut client = Client::open(recorder.clone(), MemLog::default()).unwrap();
    let read = run(&mut client);
    (recorder.take().iter().map(rendered).collect(), read)
}

fn warm_store(volume: VolumeRecord) -> Shared {
    store(takeover_tests::shard_record(), volume)
}

#[test]
fn a_shared_restart_and_takeover_issue_the_store_requests_of_the_base_and_return_their_committed_read()
 {
    let store = warm_store(volume_record());
    let (requests, read) = traced(&store, |client| {
        let restarted = restart()
            .run(client, &sample(), &mut Card::new())
            .expect("the restart");
        *restarted.read().value()
    });
    assert_eq!(
        requests,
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
        ],
        "the restart"
    );
    let stored = crate::failover::restart::tests::shard_now(&store);
    assert_eq!(
        read, stored,
        "the restart returns the record its bump committed"
    );
    assert!(read.checkpoint.is_some() && read.attempts == 5);

    let store = warm_store(takeover_tests::with_c());
    let (requests, read) = traced(&store, |client| {
        let reservation = takeover_tests::a_holds_c_registered();
        let mut card = takeover_tests::Card::new(takeover_tests::c_pair(), &reservation);
        let taken = takeover_tests::takeover_of(&store, takeover_tests::c_host())
            .run(client, &takeover_tests::stored_c(), &mut card)
            .expect("the takeover");
        *taken.read().value()
    });
    assert_eq!(
        requests,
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
        ],
        "the takeover"
    );
    let stored = crate::failover::restart::tests::shard_now(&store);
    assert_eq!(
        read, stored,
        "the takeover returns the read of its last tenure check"
    );
}
